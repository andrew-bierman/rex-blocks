//! The real binary against real files and processes. A script stands in for `rex`
//! where a failure has to be forced; tests/e2e_rex.py covers a real Rex server.
#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

fn sidecar(home: &Path) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_rex-blocks"));
    c.env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", home)
        .args(["--origin", "b", "--session", "s"])
        .stdin(Stdio::null());
    c
}

/// An executable `rex` stand-in. `$D` is its directory.
fn fake_rex(dir: &Path, body: &str) -> PathBuf {
    let path = dir.join("rex");
    fs::write(&path, format!("#!/bin/sh\nD='{}'\n{body}\n", dir.display())).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    path
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

#[test]
fn an_empty_origin_or_session_is_a_usage_error() {
    let dir = tempfile::tempdir().unwrap();
    let rex = fake_rex(dir.path(), r#"echo "$@" >> "$D/calls""#);
    for (origin, session) in [("", "s"), ("b", "")] {
        let out = Command::new(env!("CARGO_BIN_EXE_rex-blocks"))
            .args(["--origin", origin, "--session", session, "--type-command=x"])
            .env("REX_BLOCKS_REX", &rex)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(2), "{}", stderr(&out));
    }
    assert!(!dir.path().join("calls").exists(), "rex was called");
}

#[test]
fn a_failed_read_back_clears_the_typed_line() {
    let dir = tempfile::tempdir().unwrap();
    let rex = fake_rex(
        dir.path(),
        r#"for last; do :; done
case "$1 $last" in
"capture "*)
  [ -e "$D/once" ] && { echo boom >&2; exit 1; }
  : > "$D/once"; echo '$ ' ;;
*" process") echo '{"child":{"pid":1,"name":"bash"},"foreground":{"pid":1,"name":"bash"}}' ;;
*) echo "$last" >> "$D/writes" ;;
esac"#,
    );
    let out = sidecar(dir.path())
        .arg("--type-command=echo LEFTOVER")
        .env("REX_BLOCKS_REX", &rex)
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(stderr(&out).contains("boom"), "{}", stderr(&out));
    let writes = fs::read_to_string(dir.path().join("writes")).unwrap();
    let writes: Vec<&str> = writes.lines().collect();
    assert_eq!(writes.len(), 3, "clear, command, clear: {writes:?}");
    assert!(writes[1].contains("echo LEFTOVER"), "{writes:?}");
    assert_eq!(writes[2], writes[0], "the line was not cleared");
}

#[test]
fn the_deadline_also_stops_what_a_rex_wrapper_started() {
    let dir = tempfile::tempdir().unwrap();
    let rex = fake_rex(dir.path(), r#"sh -c 'sleep 12; : > "$0/late"' "$D""#);
    let t0 = Instant::now();
    let out = sidecar(dir.path())
        .arg("--type-command=x")
        .env("REX_BLOCKS_REX", &rex)
        .output()
        .unwrap();
    assert!(stderr(&out).contains("no answer"), "{}", stderr(&out));
    std::thread::sleep(Duration::from_secs(14).saturating_sub(t0.elapsed()));
    assert!(!dir.path().join("late").exists(), "the wrapped call ran on");
}

#[test]
fn a_silent_rex_failure_names_the_status() {
    let dir = tempfile::tempdir().unwrap();
    let rex = fake_rex(dir.path(), "exit 7");
    let out = sidecar(dir.path())
        .arg("--type-command=x")
        .env("REX_BLOCKS_REX", &rex)
        .output()
        .unwrap();
    assert!(stderr(&out).contains("exit status: 7"), "{}", stderr(&out));
}

#[test]
fn without_a_terminal_the_tui_reports_an_error() {
    let dir = tempfile::tempdir().unwrap();
    // `setsid` drops the controlling terminal, which crossterm would otherwise open.
    let out = Command::new("setsid")
        .args(["-w", env!("CARGO_BIN_EXE_rex-blocks")])
        .args(["--origin", "b", "--session", "s"])
        .env("HOME", dir.path())
        .stdin(Stdio::null())
        .output();
    let Ok(out) = out else {
        return; // macOS has no setsid
    };
    assert_eq!(out.status.code(), Some(1), "{}", stderr(&out));
    assert!(
        stderr(&out).contains("needs a terminal"),
        "{}",
        stderr(&out)
    );
}

#[test]
fn list_prints_its_rows_when_stderr_is_closed() {
    let dir = tempfile::tempdir().unwrap();
    let ledger = dir.path().join("l.jsonl");
    fs::write(
        &ledger,
        "junk\n{\"ts\":1,\"cmd\":\"echo hi\",\"rex_block\":\"b\"}\n",
    )
    .unwrap();
    let (reader, writer) = std::io::pipe().unwrap();
    drop(reader);
    let out = sidecar(dir.path())
        .arg("--list")
        .arg("--ledger")
        .arg(&ledger)
        .stdout(Stdio::piped())
        .stderr(writer)
        .spawn()
        .unwrap()
        .wait_with_output()
        .unwrap();
    assert!(out.status.success(), "{:?}", out.status);
    assert!(String::from_utf8_lossy(&out.stdout).contains("echo hi"));
}

#[test]
fn a_rex_that_cannot_be_executed_does_not_hide_the_next_one_on_path() {
    let dir = tempfile::tempdir().unwrap();
    let (early, late) = (dir.path().join("early"), dir.path().join("late"));
    fs::create_dir(&early).unwrap();
    fs::create_dir(&late).unwrap();
    fs::write(early.join("rex"), "not a program").unwrap();
    fs::set_permissions(early.join("rex"), fs::Permissions::from_mode(0o644)).unwrap();
    fake_rex(&late, "echo reached >&2; exit 1");
    let path = format!("{}:{}:/usr/bin:/bin", early.display(), late.display());
    let out = sidecar(dir.path())
        .arg("--type-command=x")
        .env("PATH", path)
        .output()
        .unwrap();
    assert!(stderr(&out).contains("reached"), "{}", stderr(&out));
}

fn listed(rows: &str, extra: &[&str]) -> Vec<String> {
    let dir = tempfile::tempdir().unwrap();
    let ledger = dir.path().join("l.jsonl");
    fs::write(&ledger, rows).unwrap();
    let out = sidecar(dir.path())
        .arg("--list")
        .arg("--ledger")
        .arg(&ledger)
        .args(extra)
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", stderr(&out));
    let text = String::from_utf8(out.stdout).unwrap();
    text.lines().map(str::to_owned).collect()
}

#[test]
fn list_is_in_time_order_when_a_nested_shell_ends() {
    // The hook writes a row when its command ends, so the `bash` that ran the
    // others comes last in the file although it started first.
    let rows = r#"{"v":1,"id":"h.2.2","ts":1795500002000,"dur_ms":5,"exit":0,"cmd":"echo inner","block":"b","session":"s"}
{"v":1,"id":"h.1.1","ts":1795500001000,"dur_ms":9000,"exit":0,"cmd":"bash","block":"b","session":"s"}
"#;
    let all = listed(rows, &[]);
    assert!(
        all[0].ends_with("bash") && all[1].ends_with("echo inner"),
        "{all:?}"
    );
    let newest = listed(rows, &["--limit", "1"]);
    assert!(
        newest.len() == 1 && newest[0].ends_with("echo inner"),
        "{newest:?}"
    );
}

#[test]
fn list_shows_a_completed_command_once() {
    let rows = r#"{"id":"k1","ts":10,"cmd":"sleep 9","rex_block":"b"}
{"id":"k1","ts":10,"end":19,"exit":3,"cmd":"sleep 9","rex_block":"b"}
"#;
    assert_eq!(listed(rows, &[]), ["3\t9.0s\tunknown\t-\tsleep 9"]);
}
