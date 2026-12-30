//! Clipboard copy from a sidecar.
//!
//! Primary: OSC 52 written to our own stdout. Rex's server turns it into a
//! `clipboard_written` block event (observed); whether a given Rex
//! client then writes the system clipboard is client-dependent and UNTESTED.
//! Same escape form as rex-rune/tui (`ESC ] 52 ; c ; <b64> ESC \`).
//!
//! Optional (`--wl-copy`, Lua `wl_copy = true`): a host clipboard tool, the first
//! of `wl-copy`, `pbcopy` (macOS only), `xclip` and `xsel` on PATH. It reaches the
//! server host's clipboard, so it only helps when the Rex client runs on the same
//! machine. It has no size limit, so it also takes text too large for OSC 52.
//! UNTESTED with the real tools (it would clobber the real clipboard).
//!
//! A dedicated crate was considered (see docs/DESIGN.md): `arboard` talks to
//! the local display server, which is exactly what a sidecar behind a remote
//! client cannot rely on, and OSC 52 is one `write!`.

use std::env;
use std::ffi::OsStr;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use base64::{Engine, engine::general_purpose::STANDARD};

/// Many terminals drop OSC 52 payloads past ~100 KB; refuse rather than send junk.
pub const MAX_BYTES: usize = 100_000;

pub fn osc52(text: &str) -> Vec<u8> {
    format!("\x1b]52;c;{}\x1b\\", STANDARD.encode(text)).into_bytes()
}

/// A command that copies its stdin to the host clipboard: name and arguments.
type HostTool<'a> = (&'a str, &'a [&'a str]);

/// In order of preference. `wl-copy` stays first: it is what the option is named after.
#[cfg(target_os = "macos")]
const HOST_TOOLS: &[HostTool<'static>] = &[
    ("wl-copy", &[]),
    ("pbcopy", &[]),
    ("xclip", &["-selection", "clipboard"]),
    ("xsel", &["--clipboard", "--input"]),
];
#[cfg(not(target_os = "macos"))]
const HOST_TOOLS: &[HostTool<'static>] = &[
    ("wl-copy", &[]),
    ("xclip", &["-selection", "clipboard"]),
    ("xsel", &["--clipboard", "--input"]),
];

/// Returns a status line describing exactly what was done.
///
/// `use_wl_copy` turns on the host clipboard tool, whichever one is installed.
pub fn copy(text: &str, out: &mut impl Write, use_wl_copy: bool) -> Result<String> {
    let tool = if use_wl_copy { host_tool() } else { None };
    copy_with(text, out, use_wl_copy, tool)
}

fn copy_with(
    text: &str,
    out: &mut impl Write,
    tool_enabled: bool,
    tool: Option<HostTool<'_>>,
) -> Result<String> {
    let len = text.len();
    if len > MAX_BYTES {
        if let Some((name, args)) = tool {
            run_host_tool(name, args, text, HOST_TOOL_TIMEOUT)?;
            return Ok(format!(
                "copied {len} bytes with {name} (too large for OSC 52)"
            ));
        }
        let hint = if tool_enabled {
            "`--wl-copy` / `wl_copy = true` lifts the limit, but no host clipboard tool was found"
        } else {
            "on the same host, `--wl-copy` / `wl_copy = true` lifts the limit"
        };
        bail!("{len} bytes is too large to copy over OSC 52 (limit {MAX_BYTES}); {hint}");
    }
    out.write_all(&osc52(text))?;
    out.flush()?;
    let mut status =
        format!("sent {len} bytes via OSC 52 (may not reach clipboard; client-dependent)");
    if let Some((name, args)) = tool {
        run_host_tool(name, args, text, HOST_TOOL_TIMEOUT)?;
        status.push_str(" + ");
        status.push_str(name);
    } else if tool_enabled {
        // Not an error: the OSC 52 copy was sent and may have worked.
        status.push_str(" (no host clipboard tool found)");
    }
    Ok(status)
}

fn host_tool() -> Option<HostTool<'static>> {
    find_tool(&env::var_os("PATH")?, HOST_TOOLS)
}

/// The first of `tools` that is an executable in a directory of `path` (a PATH value).
fn find_tool<'a>(path: &OsStr, tools: &[HostTool<'a>]) -> Option<HostTool<'a>> {
    tools.iter().copied().find(|(name, _)| {
        env::split_paths(path)
            .filter(|dir| !dir.as_os_str().is_empty())
            .any(|dir| is_executable(&dir.join(name)))
    })
}

fn is_executable(path: &Path) -> bool {
    let Ok(meta) = path.metadata() else {
        return false;
    };
    #[cfg(unix)]
    if std::os::unix::fs::PermissionsExt::mode(&meta.permissions()) & 0o111 == 0 {
        return false;
    }
    meta.is_file()
}

/// The tool may wait for the compositor or X server, and the event loop waits for the tool:
/// without a deadline a stalled one would freeze the UI with no way to quit.
const HOST_TOOL_TIMEOUT: Duration = Duration::from_secs(3);

fn run_host_tool(bin: &str, args: &[&str], text: &str, timeout: Duration) -> Result<()> {
    // stdout/stderr are discarded, not inherited: anything the child printed
    // would land on the TUI's alternate screen. Null rather than piped because
    // wl-copy, xclip and xsel fork a daemon that would hold a pipe open.
    let mut child = Command::new(bin)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .with_context(|| format!("run {bin}"))?;
    // On a thread: text larger than a pipe buffer blocks until the child reads it.
    let mut stdin = child.stdin.take().with_context(|| format!("{bin} stdin"))?;
    let (tx, written) = mpsc::channel();
    let bytes = text.as_bytes().to_vec();
    thread::spawn(move || {
        let result = stdin.write_all(&bytes);
        drop(stdin); // the child reads until the end
        let _ = tx.send(result);
    });
    let deadline = Instant::now() + timeout;
    // Reap the child even when the write fails (it exited early: EPIPE),
    // otherwise it stays a zombie for the life of the sidecar.
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            bail!("{bin}: no answer after {}s", timeout.as_secs_f32());
        }
        thread::sleep(Duration::from_millis(5));
    };
    if !status.success() {
        bail!("{bin} exited with {status}");
    }
    let left = deadline.saturating_duration_since(Instant::now());
    written
        .recv_timeout(left.max(Duration::from_millis(50)))
        .with_context(|| format!("{bin} did not read the text"))?
        .with_context(|| format!("write to {bin}"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn osc52_is_base64_wrapped_with_st_terminator() {
        assert_eq!(osc52("hi"), b"\x1b]52;c;aGk=\x1b\\");
    }

    #[test]
    fn control_bytes_in_text_are_never_emitted_raw() {
        let s = String::from_utf8(osc52("a\x1b]52;c;evil\x07")).unwrap();
        assert_eq!(s.matches('\x1b').count(), 2);
        assert!(!s.contains('\x07'));
    }

    #[test]
    fn refuses_oversize() {
        let mut sink = Vec::new();
        assert!(copy(&"x".repeat(MAX_BYTES + 1), &mut sink, false).is_err());
        assert!(sink.is_empty());
    }

    #[test]
    fn missing_or_failing_host_tool_returns_error() {
        let missing = "definitely-missing-clipboard-bin";
        assert!(run_host_tool(missing, &[], "hi", HOST_TOOL_TIMEOUT).is_err());
        #[cfg(unix)]
        assert!(run_host_tool("/usr/bin/false", &[], "hi", HOST_TOOL_TIMEOUT).is_err());
    }

    #[test]
    #[cfg(unix)]
    fn child_that_exits_before_reading_reports_its_status_not_a_broken_pipe() {
        // Larger than a pipe buffer, so the write itself fails with EPIPE.
        let text = "x".repeat(MAX_BYTES);
        let e = run_host_tool("false", &[], &text, HOST_TOOL_TIMEOUT).unwrap_err();
        assert!(e.to_string().contains("exited with"), "{e}");
        // `cat` reads its input first: a tool that exits without reading races the write.
        assert!(run_host_tool("cat", &[], "hi", HOST_TOOL_TIMEOUT).is_ok());
    }

    #[test]
    #[cfg(unix)]
    fn a_host_tool_that_never_reads_or_exits_is_killed_at_the_deadline() {
        let t0 = Instant::now();
        // `yes` does neither. Larger than a pipe buffer, so the write blocks too.
        let text = "x".repeat(MAX_BYTES);
        let e = run_host_tool("yes", &[], &text, Duration::from_millis(200)).unwrap_err();
        assert!(e.to_string().contains("no answer"), "{e}");
        assert!(t0.elapsed() < Duration::from_secs(5), "{:?}", t0.elapsed());
    }

    #[cfg(unix)]
    fn install(dir: &Path, name: &str, mode: u32) {
        let path = dir.join(name);
        std::fs::write(&path, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&path, std::os::unix::fs::PermissionsExt::from_mode(mode))
            .unwrap();
    }

    #[test]
    #[cfg(unix)]
    fn wl_copy_is_preferred_wherever_it_is_on_path() {
        let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        install(a.path(), "xclip", 0o755);
        install(b.path(), "wl-copy", 0o755);
        let path = env::join_paths([a.path(), b.path()]).unwrap();
        let tool = find_tool(&path, HOST_TOOLS).unwrap();
        assert_eq!(tool.0, "wl-copy");
    }

    #[test]
    #[cfg(unix)]
    fn tool_lookup_skips_files_that_cannot_run() {
        let dir = tempfile::tempdir().unwrap();
        install(dir.path(), "wl-copy", 0o644);
        assert_eq!(find_tool(dir.path().as_os_str(), HOST_TOOLS), None);
        install(dir.path(), "xclip", 0o755);
        assert_eq!(
            find_tool(dir.path().as_os_str(), HOST_TOOLS),
            Some(("xclip", &["-selection", "clipboard"][..]))
        );
        // A directory has execute bits too.
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("wl-copy")).unwrap();
        assert_eq!(find_tool(dir.path().as_os_str(), HOST_TOOLS), None);
    }

    #[test]
    fn tool_lookup_finds_nothing_on_an_empty_path() {
        assert_eq!(find_tool(OsStr::new(""), HOST_TOOLS), None);
    }

    #[test]
    #[cfg(unix)]
    fn oversize_text_goes_to_the_host_tool_alone() {
        let dir = tempfile::tempdir().unwrap();
        let payload = dir.path().join("payload");
        let args = ["-c", r#"cat > "$1""#, "sh", payload.to_str().unwrap()];
        // Not one repeated byte, so lost or reordered chunks would show.
        let text: String = (0..MAX_BYTES).map(|n| format!("{n}\n")).collect();
        let mut sink = Vec::new();
        let status = copy_with(&text, &mut sink, true, Some(("sh", &args[..]))).unwrap();
        assert!(sink.is_empty());
        assert!(std::fs::read(&payload).unwrap() == text.as_bytes());
        assert_eq!(
            status,
            format!("copied {} bytes with sh (too large for OSC 52)", text.len())
        );
    }

    #[test]
    fn oversize_text_without_a_host_tool_is_refused_and_names_the_option() {
        let text = "x".repeat(MAX_BYTES + 1);
        for enabled in [false, true] {
            let mut sink = Vec::new();
            let e = copy_with(&text, &mut sink, enabled, None).unwrap_err();
            let e = e.to_string();
            assert!(e.contains("--wl-copy"), "{e}");
            assert!(e.contains("wl_copy = true"), "{e}");
            assert_eq!(e.contains("no host clipboard tool"), enabled, "{e}");
            assert!(sink.is_empty());
        }
    }

    #[test]
    #[cfg(unix)]
    fn normal_copy_sends_osc52_and_runs_the_host_tool_with_its_args() {
        let dir = tempfile::tempdir().unwrap();
        let (payload, seen) = (dir.path().join("payload"), dir.path().join("args"));
        // Stands in for xclip: the arguments after the two files are the tool's own.
        let args = [
            "-c",
            r#"cat > "$1"; out=$2; shift 2; printf '%s\n' "$@" > "$out""#,
            "sh",
            payload.to_str().unwrap(),
            seen.to_str().unwrap(),
            "-selection",
            "clipboard",
        ];
        let mut sink = Vec::new();
        let status = copy_with("hi", &mut sink, true, Some(("sh", &args[..]))).unwrap();
        assert_eq!(sink, osc52("hi"));
        assert_eq!(std::fs::read_to_string(&payload).unwrap(), "hi");
        assert_eq!(
            std::fs::read_to_string(&seen).unwrap(),
            "-selection\nclipboard\n"
        );
        assert!(status.contains("via OSC 52"), "{status}");
        assert!(status.ends_with(" + sh"), "{status}");
    }

    #[test]
    fn normal_copy_without_a_host_tool_still_succeeds() {
        let mut sink = Vec::new();
        let status = copy_with("hi", &mut sink, true, None).unwrap();
        assert_eq!(sink, osc52("hi"));
        assert!(status.contains("via OSC 52"), "{status}");
        assert!(status.ends_with("clipboard tool found)"), "{status}");

        let status = copy_with("hi", &mut sink, false, None).unwrap();
        assert!(!status.contains("host clipboard tool"), "{status}");
    }
}
