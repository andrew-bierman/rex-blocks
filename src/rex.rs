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

    /// Type text plus Enter into a block via the `write` block method.
    /// The docs example ends typed commands with "\r".
    pub fn type_line(&self, block: &str, line: &str) -> Result<()> {
        let args = json!({ "data": format!("{line}\r") }).to_string();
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
    fn busy_when_unknown() {
        assert!(matches!(
            pane_state_from(&json!({"child":null})),
            PaneState::Busy(_)
        ));
    }
}
