//! Thin wrapper over the `rex` CLI. We shell out instead of hand-rolling the
//! control socket protocol (see docs/DESIGN.md, "Prior art and libraries").
//!
//! Docs: CLI reference https://www.superlogical.com/rex/docs/reference/cli
//! (`rex capture`, `rex focus`, `rex block call`), block methods
//! https://www.superlogical.com/rex/docs/reference/lua (terminal methods table).

use std::ffi::OsStr;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use serde_json::{Value, json};

pub struct Rex {
    bin: String,
    session: String,
    /// Whether `rex capture` takes `--unwrap`. Assumed until it refuses the flag.
    unwrap: AtomicBool,
}

/// Resolve a bare executable name (e.g. `rex`) under minimal launchd/systemd
/// `PATH=/usr/bin:/bin`. Checks `REX_BIN_DIR`, then `PATH`, then standard user
/// and Homebrew/system install directories.
pub fn resolve_rex_bin(bin: &str) -> String {
    resolve_rex_bin_with(
        bin,
        std::env::var_os("REX_BIN_DIR").as_deref(),
        std::env::var_os("PATH").as_deref(),
        std::env::var_os("HOME").as_deref(),
    )
}

fn resolve_rex_bin_with(
    bin: &str,
    rex_bin_dir: Option<&OsStr>,
    path_env: Option<&OsStr>,
    home: Option<&OsStr>,
) -> String {
    if bin.is_empty() || bin.contains('/') || bin.contains(std::path::MAIN_SEPARATOR) {
        return bin.to_owned();
    }
    if let Some(dir) = rex_bin_dir.filter(|d| !d.is_empty()) {
        let candidate = Path::new(dir).join(bin);
        if is_executable(&candidate) {
            return candidate.to_string_lossy().into_owned();
        }
    }
    if let Some(paths) = path_env {
        for dir in std::env::split_paths(paths) {
            let candidate = dir.join(bin);
            if is_executable(&candidate) {
                return candidate.to_string_lossy().into_owned();
            }
        }
    }
    let mut fallbacks: Vec<PathBuf> = Vec::new();
    if let Some(h) = home.filter(|h| !h.is_empty()) {
        let h = Path::new(h);
        fallbacks.push(h.join(".local/bin").join(bin));
        #[cfg(target_os = "macos")]
        fallbacks.push(
            h.join("Library/Application Support/com.superlogical.rex/RexServer/Versions/Current/Rex Server.app/Contents/MacOS")
                .join(bin),
        );
    }
    fallbacks.push(Path::new("/opt/homebrew/bin").join(bin));
    fallbacks.push(Path::new("/usr/local/bin").join(bin));
    for candidate in fallbacks {
        if is_executable(&candidate) {
            return candidate.to_string_lossy().into_owned();
        }
    }
    bin.to_owned()
}

/// A shell skips a file it cannot execute and looks further along `PATH`; so must this.
fn is_executable(path: &Path) -> bool {
    let Ok(meta) = path.metadata() else {
        return false;
    };
    #[cfg(unix)]
    let runs = std::os::unix::fs::PermissionsExt::mode(&meta.permissions()) & 0o111 != 0;
    #[cfg(not(unix))]
    let runs = true;
    meta.is_file() && runs
}

/// What the origin pane is doing right now.
#[derive(Debug, PartialEq, Eq)]
pub enum PaneState {
    /// The shell is the foreground process: safe to type a command.
    Idle,
    /// Another program owns the terminal (or the state is unknown).
    Busy(String),
}

impl Rex {
    pub fn new(bin: String, session: String) -> Self {
        // An exported but empty $REX_BLOCKS_REX means "not set".
        let bin = resolve_rex_bin(if bin.is_empty() { "rex" } else { &bin });
        Rex {
            bin,
            session,
            unwrap: AtomicBool::new(true),
        }
    }

    fn run(&self, args: &[&str]) -> Result<String> {
        self.run_within(args, RUN_TIMEOUT)
    }

    /// Run `rex` with a deadline. The sidecar calls this from its event loop,
    /// so a `rex` that never returns (stalled server or socket) would otherwise
    /// freeze the UI with no way to quit: Ctrl+C is only a key event in raw mode.
    fn run_within(&self, args: &[&str], timeout: Duration) -> Result<String> {
        let mut command = Command::new(&self.bin);
        command
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        // Its own process group, so the deadline also stops what a wrapper started.
        #[cfg(unix)]
        std::os::unix::process::CommandExt::process_group(&mut command, 0);
        let mut child = command
            .spawn()
            .with_context(|| format!("run {} (is rex on PATH?)", self.bin))?;
        // Drain both pipes on threads: a capture can be far larger than a pipe
        // buffer, and the child would block on a full one.
        let drain = |pipe: Option<Box<dyn Read + Send>>| {
            let (tx, rx) = mpsc::channel();
            thread::spawn(move || {
                let mut buf = Vec::new();
                if let Some(mut p) = pipe {
                    let _ = p.read_to_end(&mut buf);
                }
                let _ = tx.send(buf);
            });
            rx
        };
        let out = drain(child.stdout.take().map(|p| Box::new(p) as _));
        let err = drain(child.stderr.take().map(|p| Box::new(p) as _));
        let name = args.first().copied().unwrap_or("");
        let deadline = Instant::now() + timeout;
        let status = loop {
            if let Some(status) = child.try_wait()? {
                break status;
            }
            if Instant::now() >= deadline {
                // Before `wait`: until the child is reaped its group ID cannot be reused.
                #[cfg(unix)]
                let _ = rustix::process::kill_process_group(
                    rustix::process::Pid::from_child(&child),
                    rustix::process::Signal::KILL,
                );
                let _ = child.kill();
                let _ = child.wait();
                bail!("rex {name}: no answer after {}s", timeout.as_secs_f32());
            }
            thread::sleep(Duration::from_millis(5));
        };
        // A background process that `rex` started can hold the pipes open after it exits.
        let finish = |rx: mpsc::Receiver<Vec<u8>>| {
            let left = deadline.saturating_duration_since(Instant::now());
            rx.recv_timeout(left.max(Duration::from_millis(50)))
                .with_context(|| format!("rex {name}: its output did not end"))
        };
        let out = finish(out)?;
        let err = finish(err)?;
        if !status.success() {
            let err = String::from_utf8_lossy(&err);
            match err.trim() {
                "" => bail!("rex {name}: {status}"),
                why => bail!("rex {name}: {why}"),
            }
        }
        Ok(String::from_utf8_lossy(&out).into_owned())
    }

    /// `rex capture --format text|vt|html`: screen plus scrollback (~64 MiB,
    /// alternate screen excluded). No per-command boundaries.
    ///
    /// Text is read with `--unwrap`, which joins soft-wrapped lines: the slicer and
    /// the prompt read-back compare whole lines, and a command longer than the pane
    /// is wide would match neither. A Rex without the flag is asked again without
    /// it, and wrapped commands stay unmatched there. vt and html are copied as the
    /// pane shows them.
    pub fn capture(&self, block: &str, format: &str) -> Result<String> {
        let mut args: Vec<&str> = vec![
            "capture",
            "-s",
            &self.session,
            "-b",
            block,
            "--format",
            format,
            "--trim",
        ];
        if format != "text" || !self.unwrap.load(Ordering::Relaxed) {
            return self.run(&args);
        }
        args.push("--unwrap");
        match self.run(&args) {
            // Only a refusal of the flag: any other failure must reach the caller as it is.
            Err(e) if e.to_string().contains("unwrap") => {
                args.pop();
                let screen = self.run(&args)?;
                // Remembered only now: an unrelated failure may print the usage text,
                // which names the flag too, and must not turn it off for good.
                self.unwrap.store(false, Ordering::Relaxed);
                Ok(screen)
            }
            result => result,
        }
    }

    /// `rex focus -s SESSION BLOCK` (positional; `-b` is not accepted).
    pub fn focus(&self, block: &str) -> Result<()> {
        self.run(&["focus", "-s", &self.session, block]).map(|_| ())
    }

    /// `focus` on the way out: a stalled server must not hold up quitting.
    pub fn focus_on_quit(&self, block: &str) {
        let _ = self.run_within(
            &["focus", "-s", &self.session, block],
            Duration::from_secs(1),
        );
    }

    /// Block method `process` (docs: terminal methods table, Lua reference):
    /// compares the shell (`child`) with the `foreground` process.
    pub fn pane_state(&self, block: &str) -> Result<PaneState> {
        let raw = self.run(&["block", "call", "-s", &self.session, "-b", block, "process"])?;
        Ok(pane_state_from(
            &serde_json::from_str(&raw).context("parse process result")?,
        ))
    }

    /// Write raw bytes into a block via the `write` block method.
    fn write(&self, block: &str, data: &str) -> Result<()> {
        let args = json!({ "data": data }).to_string();
        self.run(&[
            "block",
            "call",
            "-s",
            &self.session,
            "-b",
            block,
            "write",
            &args,
        ])
        .map(|_| ())
    }

    /// Last non-empty line of the pane's screen: the prompt line.
    fn prompt_line(&self, block: &str) -> Result<String> {
        let cap = self.capture(block, "text")?;
        Ok(cap
            .lines()
            .rev()
            .find(|l| !l.trim().is_empty())
            .unwrap_or("")
            .to_owned())
    }

    /// Run `cmd` at the pane's prompt without trusting what is already there.
    ///
    /// The shell may hold half-typed text, and `process` cannot see that. So:
    /// clear the line (ctrl+e, ctrl+u: readline/zsh emacs bindings), type the
    /// command WITHOUT Enter, read the prompt line back, and only press Enter
    /// when it is exactly the empty prompt plus the command. Anything else
    /// (vi mode, right-side prompt, or a wrapped line when this Rex cannot unwrap
    /// captures) clears the line and refuses.
    pub fn rerun(&self, block: &str, cmd: &str) -> Result<()> {
        if cmd.trim().is_empty() {
            bail!("not re-running: command is empty");
        }
        self.stage(block, cmd)?;
        self.write(block, "\r")
    }

    /// Type `cmd` at the pane's prompt without Enter, after the same busy check,
    /// clear and read-back as `rerun`. Used by the picker so it never types into
    /// a running program or appends to half-typed text.
    pub fn type_command(&self, block: &str, cmd: &str) -> Result<()> {
        if cmd.trim().is_empty() {
            bail!("not typing: command is empty");
        }
        if let PaneState::Busy(why) = self.pane_state(block)? {
            bail!("not typing: {why}");
        }
        self.stage(block, cmd)
    }

    /// Clear the line, check it is an empty prompt, type `cmd`, verify it. A command
    /// that wraps reads back as one line, unless this Rex cannot unwrap (see `capture`).
    fn stage(&self, block: &str, cmd: &str) -> Result<()> {
        const CLEAR: &str = "\u{5}\u{15}";
        // Callers check this too, but the bytes are written raw: a newline would
        // run the first line before the read-back below could refuse it.
        if cmd.chars().any(crate::ledger::is_unsafe_char) {
            bail!(
                "not typing: the command contains control characters, newlines or invisible text"
            );
        }
        self.write(block, CLEAR)?;
        std::thread::sleep(SETTLE);
        let blank = self.prompt_line(block)?;
        if !looks_like_empty_prompt(&blank) {
            bail!(
                "not typing: the line did not clear to an empty shell prompt \
                 (vi mode, a continuation prompt, or a non-readline shell)"
            );
        }
        // From here on the command may be on the line, so every failure clears it:
        // the user's next Enter must not run something that was never verified.
        let typed = self.write(block, cmd).and_then(|()| {
            std::thread::sleep(SETTLE);
            self.prompt_line(block)
        });
        let typed = match typed {
            Ok(typed) => typed,
            Err(e) => {
                let _ = self.write(block, CLEAR);
                return Err(e.context("not typing: could not read the prompt line back"));
            }
        };
        if !typed_matches(&blank, &typed, cmd) {
            let _ = self.write(block, CLEAR);
            bail!(
                "not typing: the prompt line did not read back as the command alone \
                 (vi mode, a wrapped or long command, or a right-side prompt); line cleared"
            );
        }
        Ok(())
    }
}

/// After clearing, the line must end in a prompt symbol (so leftover text such
/// as `echo PARTIAL` is not part of the "blank") and must not be a shell
/// continuation prompt (`>`, `dquote>`, `heredoc>`), where Enter would feed the
/// command into an open construct.
pub fn looks_like_empty_prompt(blank: &str) -> bool {
    let Some(last) = blank.split_whitespace().last() else {
        return false;
    };
    let continuation = last == ">"
        || (last.ends_with('>')
            && last[..last.len() - 1]
                .chars()
                .all(|c| c.is_ascii_alphabetic()));
    // Stricter than `prompt_symbol`, which only decides where output ends. The
    // shell also counts as idle while a function or sourced script waits in
    // `read -p 'Overwrite? [y/N] '`, and typing there would answer the question.
    let symbol = last
        .chars()
        .last()
        .is_some_and(|c| "$%#>".contains(c) || (!c.is_ascii() && !"…？：".contains(c)));
    let percentage = last
        .strip_suffix('%')
        .is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()));
    symbol && crate::slice::prompt_symbol(last) && !percentage && !continuation
}

/// Longest a single `rex` call may take before it is killed.
const RUN_TIMEOUT: Duration = Duration::from_secs(10);

/// Time for the shell to echo what was written before the screen is read.
const SETTLE: std::time::Duration = std::time::Duration::from_millis(200);

/// `typed` is `blank` (the empty prompt line) followed by exactly `cmd`. A wrapped
/// command matches only when the capture joined its lines (see `Rex::capture`).
pub fn typed_matches(blank: &str, typed: &str, cmd: &str) -> bool {
    let cmd = cmd.trim_end();
    !cmd.is_empty()
        && typed
            .trim_end()
            .strip_suffix(cmd)
            .is_some_and(|prefix| prefix.trim_end() == blank.trim_end())
}

/// Whether a process name is a shell. `exec python3` leaves a pane whose root process
/// is also the foreground one, and `>>>` looks like a prompt; typing there runs Python.
fn is_shell(name: &str) -> bool {
    // `-bash` is a login shell; `zsh-5.9` and `ksh93` carry a version.
    let base = name.trim_start_matches('-').split('-').next().unwrap_or("");
    let base = base.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.');
    [
        "sh", "bash", "rbash", "zsh", "fish", "dash", "ash", "busybox", "ksh", "mksh", "oksh",
        "loksh", "pdksh", "yash", "csh", "tcsh", "nu", "elvish", "xonsh", "osh", "ysh", "brush",
        "pwsh",
    ]
    .contains(&base)
}

pub fn pane_state_from(v: &Value) -> PaneState {
    let pid = |k: &str| v.get(k).and_then(|p| p.get("pid")).and_then(Value::as_i64);
    match (pid("child"), pid("foreground")) {
        (Some(c), Some(f)) if c == f && v["foreground"]["name"].as_str().is_none_or(is_shell) => {
            PaneState::Idle
        }
        (Some(_), Some(_)) => {
            let name = v["foreground"]["name"].as_str().unwrap_or("a program");
            PaneState::Busy(format!("{name} is running in the pane"))
        }
        _ => PaneState::Busy("pane process state unknown".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn idle_when_shell_is_foreground() {
        let v = json!({"child":{"pid":10,"name":"bash"},"foreground":{"pid":10,"name":"bash"}});
        assert_eq!(pane_state_from(&v), PaneState::Idle);
    }

    #[test]
    fn busy_when_other_foreground() {
        let v = json!({"child":{"pid":10,"name":"bash"},"foreground":{"pid":99,"name":"less"}});
        assert_eq!(
            pane_state_from(&v),
            PaneState::Busy("less is running in the pane".into())
        );
    }

    #[test]
    fn a_root_process_that_is_not_a_shell_is_busy() {
        let root = |name: &str| {
            pane_state_from(
                &json!({"child":{"pid":10,"name":name},"foreground":{"pid":10,"name":name}}),
            )
        };
        for shell in ["-bash", "zsh-5.9", "ksh93", "fish", "sh"] {
            assert_eq!(root(shell), PaneState::Idle, "{shell}");
        }
        for other in ["python3.14", "node", "psql", "ssh", ""] {
            assert!(matches!(root(other), PaneState::Busy(_)), "{other}");
        }
    }

    #[test]
    fn typed_line_must_be_empty_prompt_plus_command() {
        assert!(typed_matches("~/a $", "~/a $ echo hi", "echo hi"));
        assert!(typed_matches("~/a $ ", "~/a $ echo hi", "echo hi"));
        // leftover partial input would show up between prompt and command
        assert!(!typed_matches(
            "~/a $",
            "~/a $ echo PARTIAL echo hi",
            "echo hi"
        ));
        // a prompt that moved or a wrapped line that was not joined does not match either
        assert!(!typed_matches("~/a $", "hi", "echo hi"));
        assert!(!typed_matches("~/a $", "~/b $ echo hi", "echo hi"));
    }

    #[test]
    fn a_long_command_on_one_joined_line_matches() {
        let cmd = format!("echo {}", "x".repeat(195));
        assert_eq!(cmd.len(), 200);
        assert!(typed_matches("~/a $", &format!("~/a $ {cmd}"), &cmd));
        // Not joined, the last screen line holds only the end of the command.
        assert!(!typed_matches("~/a $", &cmd[160..], &cmd));
    }

    #[test]
    fn blank_must_be_an_empty_prompt() {
        assert!(looks_like_empty_prompt("~/a $"));
        assert!(looks_like_empty_prompt("user@h ~/a % "));
        assert!(looks_like_empty_prompt("❯"));
        // leftover text survived the clear and became part of the "blank"
        assert!(!looks_like_empty_prompt("~/a $ echo PARTIAL"));
        assert!(!looks_like_empty_prompt(""));
        // continuation prompts
        assert!(!looks_like_empty_prompt(">"));
        assert!(!looks_like_empty_prompt("> "));
        assert!(!looks_like_empty_prompt("dquote>"));
        assert!(!looks_like_empty_prompt("heredoc> "));
        // `read` and `select` prompts: the shell itself is waiting for an answer
        for asking in [
            "Overwrite? [y/N] ",
            "Continue?",
            "#? ",
            "say \"yes\"",
            "at 50%",
            "(y)",
        ] {
            assert!(!looks_like_empty_prompt(asking), "{asking}");
        }
        assert!(looks_like_empty_prompt("[me@host ~]$ "));
        assert!(looks_like_empty_prompt("host% "));
    }

    #[test]
    fn busy_when_unknown() {
        assert!(matches!(
            pane_state_from(&json!({"child":null})),
            PaneState::Busy(_)
        ));
    }

    fn install(path: &Path) {
        std::fs::write(path, "#!/bin/sh\n").unwrap();
        #[cfg(unix)]
        std::fs::set_permissions(path, std::os::unix::fs::PermissionsExt::from_mode(0o755))
            .unwrap();
    }

    #[test]
    fn resolves_bare_rex_under_minimal_path() {
        let dir = tempfile::tempdir().unwrap();
        let local_bin = dir.path().join(".local/bin");
        std::fs::create_dir_all(&local_bin).unwrap();
        let fake_rex = local_bin.join("rex");
        install(&fake_rex);

        let resolved = resolve_rex_bin_with(
            "rex",
            None,
            Some(OsStr::new("/usr/bin:/bin")),
            Some(dir.path().as_os_str()),
        );
        assert_eq!(resolved, fake_rex.to_string_lossy());

        // Explicit paths are preserved untouched.
        assert_eq!(
            resolve_rex_bin_with(
                "/custom/bin/rex",
                None,
                Some(OsStr::new("/usr/bin:/bin")),
                Some(dir.path().as_os_str()),
            ),
            "/custom/bin/rex"
        );
    }

    #[test]
    fn prefers_rex_bin_dir_when_present() {
        let dir = tempfile::tempdir().unwrap();
        let rex_bin_dir = dir.path().join("bundle");
        let local_bin = dir.path().join(".local/bin");
        std::fs::create_dir_all(&rex_bin_dir).unwrap();
        std::fs::create_dir_all(&local_bin).unwrap();
        let bundled = rex_bin_dir.join("rex");
        install(&bundled);
        install(&local_bin.join("rex"));

        let resolved = resolve_rex_bin_with(
            "rex",
            Some(rex_bin_dir.as_os_str()),
            Some(OsStr::new("/usr/bin:/bin")),
            Some(dir.path().as_os_str()),
        );
        assert_eq!(resolved, bundled.to_string_lossy());
    }

    #[test]
    fn typed_matches_handles_trailing_whitespace_and_rejects_empty() {
        assert!(typed_matches("~/a $", "~/a $ echo hi", "echo hi "));
        assert!(!typed_matches("~/a $", "~/a $", ""));
        assert!(!typed_matches("~/a $", "~/a $", "   "));
    }

    #[test]
    fn empty_command_rejected_before_running_rex() {
        let r = Rex::new("/nonexistent/rex".into(), "session:1".into());
        assert!(r.type_command("block:1", "").is_err());
        assert!(r.type_command("block:1", "   \t ").is_err());
        assert!(r.rerun("block:1", "  ").is_err());
    }

    /// A `Rex` whose "rex" is another program, to exercise `run_within`.
    #[cfg(unix)]
    fn fake(bin: &str) -> Rex {
        Rex {
            bin: bin.into(),
            session: "session:1".into(),
            unwrap: AtomicBool::new(true),
        }
    }

    /// A `Rex` whose "rex" is a script that logs its arguments, one line per call,
    /// to the returned file and then runs `body`.
    #[cfg(unix)]
    fn scripted(dir: &Path, body: &str) -> (Rex, PathBuf) {
        let (bin, calls) = (dir.join("rex"), dir.join("calls"));
        install(&bin);
        let script = format!("#!/bin/sh\necho \"$@\" >> '{}'\n{body}\n", calls.display());
        std::fs::write(&bin, script).unwrap();
        (fake(&bin.to_string_lossy()), calls)
    }

    #[test]
    #[cfg(unix)]
    fn only_a_text_capture_is_unwrapped() {
        let dir = tempfile::tempdir().unwrap();
        let (r, calls) = scripted(dir.path(), "echo screen");
        for format in ["text", "vt", "html"] {
            assert_eq!(r.capture("block:1", format).unwrap(), "screen\n");
        }
        assert_eq!(
            std::fs::read_to_string(calls).unwrap(),
            "capture -s session:1 -b block:1 --format text --trim --unwrap\n\
             capture -s session:1 -b block:1 --format vt --trim\n\
             capture -s session:1 -b block:1 --format html --trim\n"
        );
    }

    #[test]
    #[cfg(unix)]
    fn a_rex_without_unwrap_is_asked_once_more_and_then_remembered() {
        let dir = tempfile::tempdir().unwrap();
        let (r, calls) = scripted(
            dir.path(),
            r#"case "$*" in *--unwrap*) echo 'unknown flag: --unwrap' >&2; exit 2 ;; esac
echo screen"#,
        );
        assert_eq!(r.capture("block:1", "text").unwrap(), "screen\n");
        assert_eq!(r.capture("block:1", "text").unwrap(), "screen\n");
        let calls = std::fs::read_to_string(calls).unwrap();
        let unwrapped: Vec<bool> = calls.lines().map(|l| l.ends_with("--unwrap")).collect();
        assert_eq!(unwrapped, [true, false, false], "{calls}");
    }

    #[test]
    #[cfg(unix)]
    fn a_failure_that_only_mentions_unwrap_does_not_turn_it_off() {
        // The first two calls fail with a usage text that lists the flag.
        let dir = tempfile::tempdir().unwrap();
        let (r, calls) = scripted(
            dir.path(),
            r#"[ "$(wc -l < "${0%/*}/calls")" -gt 2 ] && { echo screen; exit 0; }
echo 'no such block; flags: --trim, --unwrap' >&2; exit 1"#,
        );
        let e = r.capture("block:1", "text").unwrap_err();
        assert!(e.to_string().contains("no such block"), "{e}");
        assert_eq!(r.capture("block:1", "text").unwrap(), "screen\n");
        let calls = std::fs::read_to_string(calls).unwrap();
        let unwrapped: Vec<bool> = calls.lines().map(|l| l.ends_with("--unwrap")).collect();
        assert_eq!(unwrapped, [true, false, true], "{calls}");
    }

    #[test]
    #[cfg(unix)]
    fn any_other_capture_failure_is_returned_without_a_retry() {
        let dir = tempfile::tempdir().unwrap();
        let (r, calls) = scripted(dir.path(), "echo boom >&2; exit 1");
        let e = r.capture("block:1", "text").unwrap_err();
        assert!(e.to_string().contains("boom"), "{e}");
        let calls = std::fs::read_to_string(calls).unwrap();
        assert_eq!(calls.lines().count(), 1, "{calls}");
    }

    /// A pane 18 columns wide, as `rex capture` shows it: once the command is typed,
    /// its line is whole only in a capture with `--unwrap`.
    #[cfg(unix)]
    const NARROW_PANE: &str = r#"d=${0%/*}
case "$1" in
capture)
  if [ ! -e "$d/typed" ]; then echo '$ '
  else
    case "$*" in
    *--unwrap) echo '$ echo aaaaaaaaaa bbbbbbbbbb' ;;
    *) printf '%s\n' '$ echo aaaaaaaaaa' 'bbbbbbbbbb' ;;
    esac
  fi ;;
*) case "$*" in *aaaaaaaaaa*) : > "$d/typed" ;; esac ;;
esac"#;

    #[test]
    #[cfg(unix)]
    fn a_command_wider_than_the_pane_is_staged_from_an_unwrapped_capture() {
        let dir = tempfile::tempdir().unwrap();
        let (r, calls) = scripted(dir.path(), NARROW_PANE);
        r.stage("block:1", "echo aaaaaaaaaa bbbbbbbbbb").unwrap();
        let calls = std::fs::read_to_string(calls).unwrap();
        let calls: Vec<&str> = calls.lines().collect();
        // Clear, read the empty prompt, type, read the line back. Nothing is cleared after.
        assert_eq!(calls.len(), 4, "{calls:?}");
        assert!(calls[3].ends_with("--unwrap"), "{calls:?}");
    }

    #[test]
    #[cfg(unix)]
    fn a_wrapped_command_is_refused_and_cleared_when_rex_cannot_unwrap() {
        let dir = tempfile::tempdir().unwrap();
        let deny = r#"case "$*" in *--unwrap) echo 'unknown flag: --unwrap' >&2; exit 2 ;; esac"#;
        let (r, calls) = scripted(dir.path(), &format!("{deny}\n{NARROW_PANE}"));
        let e = r
            .stage("block:1", "echo aaaaaaaaaa bbbbbbbbbb")
            .unwrap_err();
        assert!(e.to_string().contains("did not read back"), "{e}");
        let calls = std::fs::read_to_string(calls).unwrap();
        let calls: Vec<&str> = calls.lines().collect();
        // Clear, refused capture, capture, type, capture of the wrapped rows, clear.
        assert_eq!(calls.len(), 6, "{calls:?}");
        assert_eq!(calls[5], calls[0], "the line was not cleared: {calls:?}");
    }

    #[test]
    #[cfg(unix)]
    fn control_characters_are_refused_before_anything_is_written() {
        // `true` would accept every `rex block call`; the guard must fire first.
        let r = fake("true");
        let e = r.rerun("block:1", "echo a\necho b").unwrap_err();
        assert!(e.to_string().contains("control characters"), "{e}");
        let e = r.stage("block:1", "echo \u{1b}[2J").unwrap_err();
        assert!(e.to_string().contains("control characters"), "{e}");
    }

    #[test]
    #[cfg(unix)]
    fn text_that_hides_or_reorders_is_refused_before_anything_is_written() {
        let r = fake("true");
        for cmd in ["echo a\u{202e}b", "echo a\u{200b}b"] {
            let e = r.stage("block:1", cmd).unwrap_err();
            assert!(e.to_string().contains("control characters"), "{e}");
        }
    }

    #[test]
    #[cfg(unix)]
    fn a_hung_rex_is_killed_at_the_deadline() {
        let t0 = Instant::now();
        let e = fake("sleep")
            .run_within(&["30"], Duration::from_millis(100))
            .unwrap_err();
        assert!(e.to_string().contains("no answer"), "{e}");
        assert!(t0.elapsed() < Duration::from_secs(5), "{:?}", t0.elapsed());
    }

    #[test]
    #[cfg(unix)]
    fn a_background_child_holding_the_pipes_does_not_outlast_the_deadline() {
        let t0 = Instant::now();
        let r = fake("sh").run_within(&["-c", "sleep 5 & echo hi"], Duration::from_millis(300));
        assert!(r.is_err());
        assert!(t0.elapsed() < Duration::from_secs(3), "{:?}", t0.elapsed());
    }

    #[test]
    #[cfg(unix)]
    fn output_larger_than_a_pipe_buffer_is_read_and_failures_carry_stderr() {
        let big = fake("sh")
            .run_within(
                &["-c", "head -c 300000 /dev/zero | tr '\\0' x"],
                Duration::from_secs(20),
            )
            .unwrap();
        assert_eq!(big.len(), 300_000);
        let e = fake("sh")
            .run_within(&["-c", "echo boom >&2; exit 3"], Duration::from_secs(20))
            .unwrap_err();
        assert!(e.to_string().contains("boom"), "{e}");
    }
}
