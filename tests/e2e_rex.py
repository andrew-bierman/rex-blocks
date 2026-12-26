#!/usr/bin/env python3
"""Workflow E2E for rex-blocks against a disposable, isolated Rex server (Python 3.9+).

Boots `rex server` on its own socket, home and XDG directories under ~/.cache,
then checks the loaded config, runs the Lua unit script and scripts/smoke.sh
inside that server, and drives the actions across panes and sessions. It never
contacts the user's own Rex server.
"""

import json
import os
from pathlib import Path
import shlex
import shutil
import signal
import subprocess
import sys
import tempfile
import time

REPO = Path(__file__).resolve().parent.parent
SHELL = ["/usr/bin/env", "PS1=$ ", "/bin/bash", "--norc", "--noprofile"]


def stop(process):
    if process.poll() is None:
        os.killpg(process.pid, signal.SIGTERM)
        try:
            process.wait(timeout=5)
        except subprocess.TimeoutExpired:
            os.killpg(process.pid, signal.SIGKILL)
            process.wait()


def interrupted(signum, _frame):
    raise SystemExit(128 + signum)


def wait_for(check, what, timeout=10):
    """Poll `check` until it returns something truthy; return that value."""
    deadline = time.monotonic() + timeout
    while True:
        value = check()
        if value:
            return value
        if time.monotonic() >= deadline:
            raise AssertionError(f"timed out waiting for {what}")
        time.sleep(0.1)


class Rex:
    def __init__(self, cli, env, root):
        self.cli, self.env, self.root = cli, env, root

    def __call__(self, *args, check=True):
        result = subprocess.run(
            [*self.cli, *args], env=self.env, cwd=self.root, text=True,
            stdin=subprocess.DEVNULL, capture_output=True, timeout=40,
        )
        if check and result.returncode != 0:
            raise AssertionError(f"rex {shlex.join(args)} failed ({result.returncode}):\n{result.stdout}{result.stderr}")
        return result

    def json(self, *args):
        at = args.index("--") if "--" in args else len(args)
        return json.loads(self(*args[:at], "--json", *args[at:]).stdout)

    def new(self, label):
        created = self.json("new", label, "--shell=none", "--", *SHELL)
        return created["session_id"], created["initial_windows"][0]["block_ids"][0]

    def capture(self, session, block):
        return self("capture", "-s", session, "-b", block, "--trim").stdout

    def wait_text(self, session, block, text):
        try:
            wait_for(lambda: text in self.capture(session, block), repr(text))
        except AssertionError as error:
            raise AssertionError(f"{error}; pane shows:\n{self.capture(session, block)}") from None

    def window_of(self, session, block):
        return self.json("block", "inspect", "-s", session, block)["block"]["window_id"]

    def blocks(self, session):
        return self("block", "ls", "-s", session, "-q", "--short=false").stdout.split()


def check_config(rex, config):
    report = rex.json("config", "check", str(config))
    # Rex warns once per action when setup() runs again; anything else is a fault.
    unexpected = [d for d in report.get("diagnostics") or []
                  if d["severity"] != "warning" or "so this definition replaces it" not in d["message"]]
    assert not unexpected, f"config diagnostics: {unexpected}"
    live = {a["name"]: a for a in rex.json("actions")["actions"] if a["name"].startswith("blocks_")}
    assert sorted(live) == ["blocks_open", "blocks_pick"], f"unexpected actions after two setup() calls: {sorted(live)}"
    for name, action in live.items():
        assert action.get("title") and action.get("description"), f"{name} lacks a title or description"
        schema = action.get("args") or {}
        assert schema.get("type") == "object" and schema.get("properties"), f"{name} args are not a typed object"
        for key, value in schema["properties"].items():
            assert value.get("type"), f"{name}.{key} is untyped"
    print("PASS config: no errors, two typed actions after setup() twice", flush=True)


def record(ledger, session, block, command, exit_code=0):
    row = {"v": 1, "kind": "command", "id": f"e2e.{time.time_ns()}", "ts": time.time_ns() // 1_000_000,
           "dur_ms": 5, "exit": exit_code, "cmd": command, "cwd": "/", "session": session, "block": block,
           "actor": "human"}
    with (ledger / "commands/2026-12-24.jsonl").open("a") as out:
        out.write(json.dumps(row) + "\n")


def check_workflows(rex, ledger, sidecar):
    session, first = rex.new("workflow")
    pinned = f"[ \"$REX_BLOCKS_REX\" = {shlex.quote(rex.env['REX_BLOCKS_REX'])} ] && printf 'pin-%s\\n' ok"
    rex("send", "-s", session, "-b", first, pinned + "\n")
    rex.wait_text(session, first, "pin-ok")
    second = rex.json("split", "-s", session, "-b", first, "--shell=none", "--", *SHELL)["block_ids"][0]
    record(ledger, session, first, "echo from-first")
    record(ledger, session, second, "echo from-second")

    # The view shows the pane it was opened for, not the focused one.
    opened = rex.json("do", "blocks_open", "-s", session, "-b", first)
    assert opened["origin"] == first, opened
    view = opened["block_id"]
    rex.wait_text(session, view, "echo from-first")
    assert "from-second" not in rex.capture(session, view), "view lists another pane's commands"
    print("PASS blocks_open: lists only the pane it was opened for", flush=True)

    # A command recorded while the view is open appears, and re-run reaches the origin pane only.
    record(ledger, session, first, "printf 'ran:%s\\n' \"$REX_BLOCK\"")
    rex.wait_text(session, view, "ran:%s")
    rex("send", "-s", session, "-b", view, "G")
    rex("send", "-s", session, "-b", view, "r")
    rex.wait_text(session, view, "Re-run")
    rex("send", "-s", session, "-b", view, "y")
    try:
        rex.wait_text(session, first, f"ran:{first}")
    except AssertionError as error:
        raise AssertionError(f"{error}\nview shows:\n{rex.capture(session, view)}") from None
    assert "ran:" not in rex.capture(session, second), "re-run reached the wrong pane"
    rex("send", "-s", session, "-b", view, "q")
    wait_for(lambda: view not in rex.blocks(session), "the view to close after q")
    print("PASS re-run: live entry ran in the origin pane only; q closed the view", flush=True)

    # block=ID may name a pane in another session.
    other, elsewhere = rex.new("caller")
    picked = rex.json("do", "blocks_pick", "-s", other, "-b", elsewhere, f"block={first}")
    assert picked.get("reason") == "no_client", f"blocks_pick missed the other session's rows: {picked}"
    # Rex lets an action change only its own session's layout, so opening a view there must say so.
    before = (rex.blocks(session), rex.blocks(other))
    refused = rex("do", "blocks_open", "-s", other, "-b", elsewhere, f"block={first}", check=False)
    assert refused.returncode != 0 and f"run it there with -s {session}" in refused.stderr, refused
    assert (rex.blocks(session), rex.blocks(other)) == before, "a refused blocks_open changed a layout"
    unknown = rex("do", "blocks_pick", "-s", other, "-b", elsewhere, "block=no-such-pane", check=False)
    assert unknown.returncode != 0 and "no pane matches block no-such-pane" in unknown.stderr, unknown
    # An unset variable in `block=$PANE` must not become the focused pane.
    before = (rex.blocks(session), rex.blocks(other))
    for action in ("blocks_open", "blocks_pick"):
        empty = rex("do", action, "-s", other, "-b", elsewhere, "block=", check=False)
        assert empty.returncode != 0 and "block is empty" in empty.stderr, empty
    assert (rex.blocks(session), rex.blocks(other)) == before, "an empty block= changed a layout"
    rex("session", "kill", other)
    print("PASS block=ID: another session's pane is listed or refused clearly; an unknown pane is an error", flush=True)

    # A label is looked up in the caller's session, even when another session has that label.
    here, here_first = rex.new("label-caller")
    here_api = rex.json("split", "-s", here, "-b", here_first, "--shell=none", "--", *SHELL)["block_ids"][0]
    far, far_first = rex.new("api")
    far_api = rex.json("split", "-s", far, "-b", far_first, "--shell=none", "--", *SHELL)["block_ids"][0]
    rex("block", "rename", "-s", here, here_api, "api")
    rex("block", "rename", "-s", far, far_api, "api")
    labelled = rex.json("do", "blocks_open", "-s", here, "-b", here_first, "block=api")
    assert labelled["origin"] == here_api, f"block=api left the caller's session: {labelled}"
    rex("session", "kill", here)
    rex("session", "kill", far)
    print("PASS block=LABEL: resolves in the caller's session, not one with that label", flush=True)

    # Rex caps a prompt at 512 KiB; reaching the "no client" answer means it accepted this one.
    # A separate ledger, so these rows stay out of the other checks.
    big = rex.root / "big.jsonl"
    with big.open("w") as out:
        for i in range(500):
            out.write(json.dumps({"ts": 1000 + i, "cmd": f"echo {i} " + "x" * 1500, "rex_block": first}) + "\n")
    picked = rex.json("do", "blocks_pick", "-s", session, "-b", first, f"ledger={big}")
    assert picked.get("reason") == "no_client", f"a long history broke the prompt: {picked}"
    print("PASS blocks_pick: a long history fits Rex's prompt limit", flush=True)

    # A sidecar that fails without a word still gets a reason.
    silent = rex.root / "bin/silent"
    silent.write_text("#!/bin/sh\nexit 3\n")
    silent.chmod(0o700)
    failed = rex("do", "blocks_open", "-s", session, "-b", first, f"binary={silent}", check=False)
    assert failed.returncode != 0 and "exit 3" in failed.stderr, failed
    print("PASS blocks_open: a silent failure names the exit status", flush=True)

    # A panel belongs to the origin's window, even when another window is active.
    home = rex.window_of(session, first)
    away = rex.json("run", "-s", session, "--shell=none", "--", *SHELL)["block_ids"][0]
    assert rex.window_of(session, away) != home
    panel = rex.json("do", "blocks_open", "-s", session, "-b", first, "placement=panel")
    assert panel["placement"] == "panel" and rex.window_of(session, panel["block_id"]) == home, panel
    rex.wait_text(session, panel["block_id"], "echo from-first")
    rex("send", "-s", session, "-b", panel["block_id"], "q")
    wait_for(lambda: panel["block_id"] not in rex.blocks(session), "the panel to close")
    print("PASS panel: opens in the origin pane's window, not the active one", flush=True)

    # Pasted text is not key presses: `ry` must not re-run anything.
    view = rex.json("do", "blocks_open", "-s", session, "-b", first)["block_id"]
    rex.wait_text(session, view, "echo from-first")
    shown = rex.capture(session, first)
    rex("send", "-s", session, "-b", view, "\x1b[200~ry\x1b[201~")
    rex.wait_text(session, view, "paste ignored")
    assert rex.capture(session, first) == shown, "pasted text ran a command"
    rex("send", "-s", session, "-b", view, "q")
    wait_for(lambda: view not in rex.blocks(session), "the view to close")
    print("PASS paste: pasted text runs nothing", flush=True)

    # `exec python3` makes Python the pane's root process; its `>>>` must not pass for a shell prompt.
    rex("send", "-s", session, "-b", second, "exec python3 -q\n")
    rex.wait_text(session, second, ">>>")
    record(ledger, session, second, "print(6*7)")
    view = rex.json("do", "blocks_open", "-s", session, "-b", second)["block_id"]
    rex.wait_text(session, view, "print(6*7)")
    rex("send", "-s", session, "-b", view, "G")
    rex("send", "-s", session, "-b", view, "r")
    rex.wait_text(session, view, "Re-run")
    rex("send", "-s", session, "-b", view, "y")
    rex.wait_text(session, view, "not re-running: python3")
    assert "print" not in rex.capture(session, second), "a command was typed into Python"
    rex("send", "-s", session, "-b", view, "q")
    wait_for(lambda: view not in rex.blocks(session), "the view to close")
    print("PASS re-run: refused when the pane's root process is not a shell", flush=True)

    # Rex reads an empty block ID as the focused pane, so the sidecar must not pass one on.
    shown = rex.capture(session, first)
    rex("focus", "-s", session, first)
    typed = subprocess.run([sidecar, "--origin", "", "--session", session, "--type-command=echo wrong-pane"],
                           env=rex.env, text=True, capture_output=True, timeout=40)
    assert typed.returncode == 2, typed
    assert rex.capture(session, first) == shown, "an empty --origin typed into the focused pane"
    print("PASS --type-command: an empty --origin is refused", flush=True)

    # A failed open must not leave a pane behind.
    before = rex.blocks(session)
    failed = rex("do", "blocks_open", "-s", session, "-b", first, "binary=/nonexistent/rex-blocks", check=False)
    assert failed.returncode != 0 and "binary not usable" in failed.stderr, failed
    assert rex.blocks(session) == before, "a failed blocks_open left a pane behind"
    print("PASS blocks_open: failure leaves the layout unchanged", flush=True)

    rex("session", "kill", session)


def run_fixture(rex, root, sidecar, command, label):
    env = dict(rex.env, REX_BLOCKS_DIR=str(REPO), REX_BLOCKS_BIN=str(sidecar))
    process = subprocess.Popen(command, env=env, cwd=REPO, stdin=subprocess.DEVNULL, start_new_session=True)
    try:
        status = process.wait(timeout=180)
    finally:
        stop(process)
    assert status == 0, f"{label} exited {status}"
    print(f"PASS {label}", flush=True)


def run(root, binary, sidecar):
    socket = root / "rex.sock"
    endpoint = f"unix://{socket}"
    ledger = root / "ledger dir"
    (ledger / "commands").mkdir(parents=True)
    config = root / "config/rex/init.lua"
    config.parent.mkdir(parents=True)
    setup = f"setup({{ binary = {json.dumps(str(sidecar))}, ledger = {json.dumps(str(ledger))}, bind = 'ctrl+b>B' }})"
    config.write_text(
        f"package.path = {json.dumps(str(REPO / 'lua/?.lua'))} .. ';' .. package.path\n"
        f"require('rex_blocks').{setup}\nrequire('rex_blocks').{setup}\n"
    )
    (root / "bin").mkdir()
    env = {
        "HOME": str(root), "PATH": f"{root}/bin:/usr/bin:/bin", "SHELL": "/bin/sh",
        "TMPDIR": str(root), "LC_ALL": "C.UTF-8", "TERM": "xterm-256color",
    }
    for name in ("CONFIG", "CACHE", "DATA", "STATE", "RUNTIME"):
        directory = root / name.lower()
        directory.mkdir(mode=0o700, exist_ok=True)
        env[f"XDG_{name}_HOME" if name != "RUNTIME" else "XDG_RUNTIME_DIR"] = str(directory)

    # Rex gives panes REX_BIN_DIR but no server address, so a bare `rex` in a fixture pane
    # would reach the user's own server. REX_BLOCKS_REX pins the sidecar to this shim instead.
    cli = [binary, "--server", endpoint, "--autostart=false", "--timeout=20s"]
    shim = root / "bin/rex"
    shim.write_text(f'#!/bin/sh\n[ -S {shlex.quote(str(socket))} ] || exit 4\nexec {shlex.join(cli)} "$@"\n')
    shim.chmod(0o700)
    env["REX_BLOCKS_REX"] = str(shim)
    rex = Rex(cli, env, root)

    with (root / "rex.log").open("w+") as log:
        server = subprocess.Popen(
            [binary, "--autostart=false", "server", "run", "--listen", endpoint,
             "--config", str(config), "--state-dir", str(root / "server"),
             "--block-dir", str(root / "blocks"), "--restore=false", "--tailscale=false",
             "--no-fs", "--log-level=warn"],
            env=env, cwd=root, stdin=subprocess.DEVNULL, stdout=log, stderr=log, start_new_session=True,
        )
        try:
            wait_for(lambda: server.poll() is not None or socket.is_socket(), "the disposable Rex server")
            identity = rex.json("whoami")
            assert (identity["endpoint"], identity["pid"], identity["session_count"]) == (endpoint, server.pid, 0), (
                f"unexpected Rex fixture identity: {identity}")
            print(f"Isolated Rex {identity['rex_version']} (API {identity['api_revision']})", flush=True)
            check_config(rex, config)
            run_fixture(rex, root, sidecar, [str(shim), "do", "tests/lua_unit.lua"], "Lua unit script in real Rex")
            check_workflows(rex, ledger, sidecar)
            run_fixture(rex, root, sidecar, ["bash", "scripts/smoke.sh"], "scripts/smoke.sh")
            assert not rex.json("session", "ls")["sessions"], "the E2E run left sessions behind"
        except BaseException:
            log.seek(0)
            print(log.read(), file=sys.stderr, end="")
            raise
        finally:
            stop(server)
    assert rex("whoami", check=False).returncode != 0, "the disposable Rex server is still reachable"
    print("PASS teardown: no sessions left, server stopped", flush=True)


def main():
    for signum in (signal.SIGTERM, signal.SIGINT, signal.SIGHUP):
        signal.signal(signum, interrupted)
    rex = os.environ.get("REX_BIN") or shutil.which("rex")
    if rex is None:
        raise SystemExit("Rex is required for the isolated E2E suite")
    sidecar = Path(os.environ.get("REX_BLOCKS_BIN") or REPO / "target/debug/rex-blocks").resolve()
    if not sidecar.is_file():
        raise SystemExit(f"missing {sidecar}; run cargo build --locked first")
    # A short path of our own: TMPDIR can be /tmp, or too long for a Unix socket.
    base = Path.home() / ".cache/rex-blocks/t"
    base.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="r-", dir=base) as tmp:
        run(Path(tmp), os.path.abspath(rex), sidecar)


if __name__ == "__main__":
    main()
