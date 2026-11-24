//! Thin wrapper over the `rex` CLI. We shell out instead of hand-rolling the
//! control socket protocol (see docs/DESIGN.md, "Prior art and libraries").
//!
//! Docs: CLI reference https://www.superlogical.com/rex/docs/reference/cli
//! (`rex capture`, `rex focus`, `rex block call`), block methods
//! https://www.superlogical.com/rex/docs/reference/lua (terminal methods table).

use std::process::Command;

use anyhow::{Context, Result, bail};
use serde_json::{Value, json};

pub struct Rex {
    bin: String,
    session: String,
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
        Rex { bin, session }
    }

    fn run(&self, args: &[&str]) -> Result<String> {
        let out = Command::new(&self.bin)
            .args(args)
            .output()
            .with_context(|| format!("run {} (is rex on PATH?)", self.bin))?;
        if !out.status.success() {
            bail!(
                "rex {}: {}",
                args.first().unwrap_or(&""),
                String::from_utf8_lossy(&out.stderr).trim()
            );
        }
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    }

    /// `rex capture --format text|vt|html`: screen plus scrollback (~64 MiB,
    /// alternate screen excluded). No per-command boundaries.
    pub fn capture(&self, block: &str, format: &str) -> Result<String> {
        self.run(&[
            "capture",
            "-s",
            &self.session,
            "-b",
            block,
            "--format",
            format,
            "--trim",
        ])
    }

    /// `rex focus -s SESSION BLOCK` (positional; `-b` is not accepted).
    pub fn focus(&self, block: &str) -> Result<()> {
        self.run(&["focus", "-s", &self.session, block]).map(|_| ())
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
    /// (vi mode, wrapped line, right-side prompt) clears the line and refuses.
    pub fn rerun(&self, block: &str, cmd: &str) -> Result<()> {
        const CLEAR: &str = "\u{5}\u{15}";
        self.write(block, CLEAR)?;
        std::thread::sleep(SETTLE);
        let blank = self.prompt_line(block)?;
        self.write(block, cmd)?;
        std::thread::sleep(SETTLE);
        let typed = self.prompt_line(block)?;
        if !typed_matches(&blank, &typed, cmd) {
            let _ = self.write(block, CLEAR);
            bail!(
                "not re-running: the prompt line did not read back as the command alone \
                 (vi mode, a wrapped or long command, or a right-side prompt); line cleared"
            );
        }
        self.write(block, "\r")
    }
}

/// Time for the shell to echo what was written before the screen is read.
const SETTLE: std::time::Duration = std::time::Duration::from_millis(200);

/// `typed` is `blank` (the empty prompt line) followed by exactly `cmd`.
pub fn typed_matches(blank: &str, typed: &str, cmd: &str) -> bool {
    typed
        .trim_end()
        .strip_suffix(cmd)
        .is_some_and(|prefix| prefix.trim_end() == blank.trim_end())
}

pub fn pane_state_from(v: &Value) -> PaneState {
    let pid = |k: &str| v.get(k).and_then(|p| p.get("pid")).and_then(Value::as_i64);
    match (pid("child"), pid("foreground")) {
        (Some(c), Some(f)) if c == f => PaneState::Idle,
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
    fn typed_line_must_be_empty_prompt_plus_command() {
        assert!(typed_matches("~/a $", "~/a $ echo hi", "echo hi"));
        assert!(typed_matches("~/a $ ", "~/a $ echo hi", "echo hi"));
        // leftover partial input would show up between prompt and command
        assert!(!typed_matches(
            "~/a $",
            "~/a $ echo PARTIAL echo hi",
            "echo hi"
        ));
        // a prompt that moved or a wrapped line does not match either
        assert!(!typed_matches("~/a $", "hi", "echo hi"));
        assert!(!typed_matches("~/a $", "~/b $ echo hi", "echo hi"));
    }

    #[test]
    fn busy_when_unknown() {
        assert!(matches!(
            pane_state_from(&json!({"child":null})),
            PaneState::Busy(_)
        ));
    }
}
