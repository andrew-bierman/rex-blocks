#!/usr/bin/env python3
"""Drive the real rex-blocks TUI in a pseudo-terminal with real ledger and bookmark files.

A small script stands in for `rex`, so no Rex server is contacted; HOME and the XDG
directories are throwaway ones under ~/.cache. tests/e2e_rex.py covers a real server.
"""

import base64
import fcntl
import json
import os
from pathlib import Path
import pty
import re
import select
import signal
import struct
import subprocess
import sys
import tempfile
import termios
import time

REPO = Path(__file__).resolve().parent.parent
SIDECAR = Path(os.environ.get("REX_BLOCKS_BIN") or REPO / "target/debug/rex-blocks").resolve()


def row(ident, cmd, ts=None):
    return json.dumps({"v": 1, "id": ident, "ts": ts or time.time_ns() // 1_000_000, "dur_ms": 5, "exit": 0,
                       "cmd": cmd, "cwd": "/w", "block": "b", "session": "s"}, ensure_ascii=False) + "\n"


class Tui:
    """One sidecar on its own pty. `out` is everything it has written."""

    def __init__(self, home, ledger, rex_script="exit 0", size=(24, 100)):
        self.rex = home / "rex"
        self.rex.write_text(f"#!/bin/sh\n{rex_script}\n")
        self.rex.chmod(0o700)
        env = {"PATH": "/usr/bin:/bin", "HOME": str(home), "XDG_DATA_HOME": str(home / "data"),
               "TERM": "xterm-256color", "LC_ALL": "C.UTF-8", "REX_BLOCKS_REX": str(self.rex)}
        self.master, self.slave = pty.openpty()
        fcntl.ioctl(self.slave, termios.TIOCSWINSZ, struct.pack("HHHH", *size, 0, 0))
        self.before = termios.tcgetattr(self.slave)
        self.out = b""

        def take_terminal():
            fcntl.ioctl(0, termios.TIOCSCTTY, 0)

        self.process = subprocess.Popen(
            [SIDECAR, "--origin", "b", "--session", "s", "--ledger", str(ledger)], env=env, cwd=home,
            stdin=self.slave, stdout=self.slave, stderr=self.slave, start_new_session=True,
            preexec_fn=take_terminal)

    def __enter__(self):
        return self

    def __exit__(self, *_):
        if self.process.poll() is None:
            self.process.kill()
        self.process.wait()
        os.close(self.master)
        os.close(self.slave)

    def pump(self, seconds=0.05):
        end = time.monotonic() + seconds
        while (left := end - time.monotonic()) > 0:
            if select.select([self.master], [], [], left)[0]:
                self.out += os.read(self.master, 65536)

    def wait(self, text, timeout=8, since=0):
        deadline = time.monotonic() + timeout
        while text.encode() not in self.out[since:]:
            assert time.monotonic() < deadline, f"no {text!r} in {self.out[since:]!r}"
            self.pump()

    def cpu(self):
        """CPU seconds used so far. Needs /proc."""
        fields = Path(f"/proc/{self.process.pid}/stat").read_text().rsplit(")", 1)[1].split()
        return (int(fields[11]) + int(fields[12])) / os.sysconf("SC_CLK_TCK")

    def key(self, keys):
        os.write(self.master, keys.encode())

    def wait_exit(self, timeout):
        """Seconds until the process ended. Keeps reading, or a full pty would block it."""
        start = time.monotonic()
        while self.process.poll() is None:
            assert time.monotonic() - start < timeout, f"still running after {timeout}s"
            self.pump()
        took = time.monotonic() - start
        self.pump(0.1)
        return took

    def assert_restored(self, how):
        for sequence in (b"\x1b[?1049l", b"\x1b[?2004l"):
            assert sequence in self.out, f"{how}: {sequence!r} not sent"
        assert termios.tcgetattr(self.slave) == self.before, f"{how}: terminal modes not restored"


def check_terminal_is_restored(home, ledger):
    for how, leave in [
        ("q", lambda t: t.key("q")),
        ("Ctrl+C", lambda t: t.key("\x03")),
        ("SIGTERM", lambda t: t.process.send_signal(signal.SIGTERM)),
        ("SIGINT", lambda t: t.process.send_signal(signal.SIGINT)),
    ]:
        with Tui(home, ledger) as tui:
            tui.wait("first")
            leave(tui)
            tui.wait_exit(5)
            assert tui.process.returncode == 0, f"{how}: {tui.process.returncode}"
            tui.assert_restored(how)
    print("PASS terminal: restored after q, Ctrl+C, SIGTERM and SIGINT", flush=True)


def check_quit_with_a_stalled_rex(home, ledger):
    with Tui(home, ledger, rex_script="exec sleep 30") as tui:
        tui.wait("first")
        tui.key("q")
        took = tui.wait_exit(8)
        assert took < 4, f"q took {took:.1f}s"
    print("PASS quit: a stalled rex does not hold it up", flush=True)


def check_bookmarks(home, ledger):
    stars = home / "data/rex-blocks/bookmarks.json"
    stars.parent.mkdir(parents=True, exist_ok=True)
    stars.write_text('["a","b"')
    with Tui(home, ledger) as tui:
        tui.wait("first")
        tui.key("b")
        tui.wait("overwriting")
    assert stars.read_text() == '["a","b"', "a damaged bookmarks file was overwritten"

    target = home / "dotfiles.json"
    target.write_text('["a"]')
    stars.unlink()
    stars.symlink_to(target)
    with Tui(home, ledger) as tui:
        tui.wait("first")
        tui.key("b")
        tui.wait("★")
        tui.pump(0.3)
    assert stars.is_symlink() and "a" in json.loads(target.read_text()), "the symlink was replaced"
    assert len(json.loads(target.read_text())) == 2, target.read_text()
    stars.unlink()
    print("PASS bookmarks: a damaged file is kept, a symlink is followed", flush=True)


def check_concurrent_stars(home):
    ledger = home / "four.jsonl"
    ledger.write_text("".join(row(f"id{i}", f"row{i}", 1000 + i) for i in range(4)))
    stars = home / "data/rex-blocks/bookmarks.json"
    for attempt in range(5):
        stars.unlink(missing_ok=True)
        tuis = [Tui(home, ledger) for _ in range(4)]
        try:
            for up, tui in enumerate(tuis):
                tui.wait("row0")
                tui.key("k" * up)
                tui.pump(0.1)
            for tui in tuis:
                tui.key("b")
            for tui in tuis:
                tui.wait("★")
                tui.pump(0.2)
        finally:
            for tui in tuis:
                tui.__exit__()
        saved = json.loads(stars.read_text())
        assert saved == ["id0", "id1", "id2", "id3"], f"round {attempt}: only {saved} survived"
    print("PASS bookmarks: stars set by four sidecars at once all survive", flush=True)


def check_copy_live_output(home):
    ledger = home / "live.jsonl"
    ledger.write_text(row("x", "echo hi"))
    (home / "screen").write_text("~/a main\n❯ echo hi\nhi there\n\n~/a main\n❯ \n")
    script = f'[ "$1" = capture ] && cat "{home}/screen"\nexit 0'
    with Tui(home, ledger, rex_script=script) as tui:
        tui.wait("echo")
        tui.key("\r")
        tui.wait("there")
        tui.key("y")
        tui.wait("\x1b]52;")
        tui.pump(0.3)
        payload = re.search(rb"\x1b\]52;[^;]*;([A-Za-z0-9+/=]*)", tui.out).group(1)
    assert base64.b64decode(payload).decode() == "hi there", base64.b64decode(payload)
    print("PASS copy: live output without the upper line of the next prompt", flush=True)


def check_live_output_of_an_earlier_run(home):
    # `clear` removed the first run from the screen, so only the ledger knows there were two.
    ledger = home / "twice.jsonl"
    ledger.write_text(row("run1", "make", 1000) + row("clear", "clear", 2000) + row("run2", "make", 3000))
    (home / "screen").write_text("$ make\nsecond-run\n$ \n")
    script = f'[ "$1" = capture ] && cat "{home}/screen"\nexit 0'
    for keys, repeated in (("g\r", True), ("G\r", False)):
        with Tui(home, ledger, rex_script=script) as tui:
            tui.wait("clear")
            tui.key(keys)
            tui.wait("second-run")
            tui.pump(0.3)
            assert (b"more than once" in tui.out) == repeated, f"{keys!r}: {tui.out!r}"
    print("PASS live: output of a later run is not passed off as an earlier one's", flush=True)


def check_full_list_stays_responsive(home):
    if not Path("/proc/self/stat").exists():
        print("SKIP full list: needs /proc", flush=True)
        return
    ledger = home / "full.jsonl"
    ledger.write_text("".join(row(f"id{i}", f"command-{i}", 1000 + i) for i in range(20_000)))
    with Tui(home, ledger) as tui:
        tui.wait("command-19999", timeout=60)
        before, mark = tui.cpu(), len(tui.out)
        tui.key("k" * 40 + "/")
        tui.wait("type to filter", timeout=120, since=mark)
        # CPU time, not elapsed time, so a busy machine does not fail this.
        used = tui.cpu() - before
    assert used < 4, f"41 keys on a full list took {used:.1f}s of CPU"
    print("PASS list: 20,000 rows do not slow down each key", flush=True)


def check_long_capture_stays_responsive(home):
    if not Path("/proc/self/stat").exists():
        print("SKIP long capture: needs /proc", flush=True)
        return
    ledger = home / "long.jsonl"
    ledger.write_text(row("x", "make all"))
    # Only changed cells are redrawn, so the last line shares no character with the others.
    (home / "screen").write_text(
        "$ make all\n" + "".join(f"out-{i} {'x' * 70}\n" for i in range(100_000)) + "=FINISHED=\n$ \n")
    script = f'[ "$1" = capture ] && cat "{home}/screen"\nexit 0'
    with Tui(home, ledger, rex_script=script) as tui:
        tui.wait("make")
        tui.key("\r")
        tui.wait("out-0", timeout=60)
        before, mark = tui.cpu(), len(tui.out)
        tui.key("j" * 40 + "G")
        tui.wait("=FINISHED=", timeout=120, since=mark)
        used = tui.cpu() - before
    assert used < 2, f"41 keys on a long capture took {used:.1f}s of CPU"
    print("PASS live: 100,000 lines of output do not slow down each key", flush=True)


def check_late_row_beside_a_large_file(home):
    ledger = home / "ledger"
    (ledger / "commands").mkdir(parents=True)
    old, new = (ledger / f"commands/2026-12-{day}.jsonl" for day in (24, 25))
    old.write_text(row("old", "older"))
    filler = json.dumps({"ts": 1, "cmd": "x" * 100_000, "rex_block": "other"}) + "\n"
    new.write_text(filler * 90 + row("new", "newest"))
    with Tui(home, ledger) as tui:
        tui.wait("newest", timeout=20)
        with old.open("a") as out:
            out.write(row("late", "laterow"))
        tui.wait("laterow")
    print("PASS tail: a late row in yesterday's file appears beside a large file for today", flush=True)


def check_completed_row(home):
    ledger = home / "running.jsonl"
    running = {"id": "k1", "ts": time.time(), "cmd": "slowbuild", "rex_block": "b"}
    ledger.write_text(json.dumps(running) + "\n")
    with Tui(home, ledger) as tui:
        tui.wait("slowbuild")
        assert "✗".encode() not in tui.out
        with ledger.open("a") as out:
            out.write(json.dumps({**running, "end": running["ts"] + 2, "exit": 7}) + "\n")
        tui.wait("✗7")
    print("PASS tail: a running command is updated when its completed row arrives", flush=True)


def check_permissions(home):
    if os.geteuid() == 0:
        print("SKIP permissions: running as root", flush=True)
        return
    commands = home / "locked/commands"
    commands.mkdir(parents=True)
    (commands / "2026-12-24.jsonl").write_text(row("o", "older"))
    newest = commands / "2026-12-25.jsonl"
    with newest.open("w") as out:
        out.truncate(9 << 20)
    newest.chmod(0)

    def listing():
        return subprocess.run([SIDECAR, "--origin", "b", "--session", "s", "--list", "--ledger", str(commands.parent)],
                              text=True, capture_output=True, timeout=30)

    seen = listing()
    assert seen.returncode == 0 and "older" in seen.stdout and "1 ledger files unreadable" in seen.stderr, seen
    commands.chmod(0)
    try:
        seen = listing()
    finally:
        commands.chmod(0o700)
    assert seen.returncode != 0 and "ermission denied" in seen.stderr, seen
    print("PASS permissions: a locked file hides no other; a locked directory is an error", flush=True)


def main():
    for signum in (signal.SIGTERM, signal.SIGHUP):
        signal.signal(signum, lambda number, _: sys.exit(128 + number))
    if not SIDECAR.is_file():
        raise SystemExit(f"missing {SIDECAR}; run cargo build --locked first")
    base = Path.home() / ".cache/rex-blocks/t"
    base.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="p-", dir=base) as tmp:
        home = Path(tmp)
        ledger = home / "l.jsonl"
        ledger.write_text(row("one", "first"))
        check_terminal_is_restored(home, ledger)
        check_quit_with_a_stalled_rex(home, ledger)
        check_bookmarks(home, ledger)
        check_concurrent_stars(home)
        check_copy_live_output(home)
        check_live_output_of_an_earlier_run(home)
        check_full_list_stays_responsive(home)
        check_long_capture_stays_responsive(home)
        check_late_row_beside_a_large_file(home)
        check_completed_row(home)
        check_permissions(home)


if __name__ == "__main__":
    main()
