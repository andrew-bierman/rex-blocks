//! Clipboard copy from a sidecar.
//!
//! Primary: OSC 52 written to our own stdout. Rex's server turns it into a
//! `clipboard_written` block event (observed); whether a given Rex
//! client then writes the system clipboard is client-dependent and UNTESTED.
//! Same escape form as rex-rune/tui (`ESC ] 52 ; c ; <b64> ESC \`).
//!
//! Optional: `wl-copy` on the server host. Only helps when the Rex client runs
//! on the same machine. UNTESTED (it would clobber the real clipboard).
//!
//! A dedicated crate was considered (see docs/DESIGN.md): `arboard` talks to
//! the local display server, which is exactly what a sidecar behind a remote
//! client cannot rely on, and OSC 52 is one `write!`.

use std::io::Write;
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

/// Returns a status line describing exactly what was done.
pub fn copy(text: &str, out: &mut impl Write, use_wl_copy: bool) -> Result<String> {
    if text.len() > MAX_BYTES {
        bail!(
            "{} bytes is too large to copy over OSC 52 (limit {MAX_BYTES})",
            text.len()
        );
    }
    out.write_all(&osc52(text))?;
    out.flush()?;
    let mut status = format!(
        "sent {} bytes via OSC 52 (may not reach clipboard; client-dependent)",
        text.len()
    );
    if use_wl_copy {
        wl_copy(text)?;
        status.push_str(" + wl-copy");
    }
    Ok(status)
}

fn wl_copy(text: &str) -> Result<()> {
    wl_copy_with("wl-copy", text, WL_COPY_TIMEOUT)
}

/// `wl-copy` waits for the compositor, and the event loop waits for `wl-copy`: without a
/// deadline a stalled one would freeze the UI with no way to quit.
const WL_COPY_TIMEOUT: Duration = Duration::from_secs(3);

fn wl_copy_with(bin: &str, text: &str, timeout: Duration) -> Result<()> {
    // stdout/stderr are discarded, not inherited: anything the child printed
    // would land on the TUI's alternate screen. Null rather than piped because
    // wl-copy forks a daemon that would hold a pipe open.
    let mut child = Command::new(bin)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .with_context(|| format!("run {bin}"))?;
    // On a thread: text larger than a pipe buffer blocks until the child reads it.
    let mut stdin = child.stdin.take().context("wl-copy stdin")?;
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
    fn missing_or_failing_wl_copy_returns_error() {
        assert!(wl_copy_with("definitely-missing-wl-copy-bin", "hi", WL_COPY_TIMEOUT).is_err());
        #[cfg(unix)]
        assert!(wl_copy_with("/usr/bin/false", "hi", WL_COPY_TIMEOUT).is_err());
    }

    #[test]
    #[cfg(unix)]
    fn child_that_exits_before_reading_reports_its_status_not_a_broken_pipe() {
        // Larger than a pipe buffer, so the write itself fails with EPIPE.
        let e = wl_copy_with("false", &"x".repeat(MAX_BYTES), WL_COPY_TIMEOUT).unwrap_err();
        assert!(e.to_string().contains("exited with"), "{e}");
        assert!(wl_copy_with("true", "hi", WL_COPY_TIMEOUT).is_ok());
    }

    #[test]
    #[cfg(unix)]
    fn a_wl_copy_that_never_reads_or_exits_is_killed_at_the_deadline() {
        let t0 = Instant::now();
        // `yes` does neither. Larger than a pipe buffer, so the write blocks too.
        let text = "x".repeat(MAX_BYTES);
        let e = wl_copy_with("yes", &text, Duration::from_millis(200)).unwrap_err();
        assert!(e.to_string().contains("no answer"), "{e}");
        assert!(t0.elapsed() < Duration::from_secs(5), "{:?}", t0.elapsed());
    }
}
