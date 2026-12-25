#!/usr/bin/env python3
"""Real isolated-Rex E2E test under minimal launchd/systemd PATH=/usr/bin:/bin."""

import json
import os
from pathlib import Path
import shutil
import signal
import subprocess
import sys
import tempfile
import time


def interrupted(signum, _frame):
    """Turn a signal into an exit so `finally` stops the server and removes the scratch directory."""
    raise SystemExit(128 + signum)


def find_rex():
    found = shutil.which("rex")
    if found:
        return os.path.abspath(found)
    for p in [
        Path.home() / ".local/bin/rex",
        Path("/opt/homebrew/bin/rex"),
        Path("/usr/local/bin/rex"),
    ]:
        if p.is_file():
            return str(p)
    raise SystemExit("rex binary not found")


def find_sidecar(repo_root: Path) -> Path:
    env_bin = os.environ.get("REX_BLOCKS_BIN")
    if env_bin:
        return Path(env_bin).resolve()
    for rel in ("target/release/rex-blocks", "target/debug/rex-blocks"):
        p = repo_root / rel
        if p.is_file():
            return p.resolve()
    raise SystemExit("rex-blocks binary not built (build release or debug first)")


def run_test(repo_root: Path, rex_bin: str, sidecar_bin: Path):
    scratch_base = Path(os.environ.get("TMPDIR") or (Path.home() / ".cache/rex-sidecar-e2e"))
    scratch_base.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="rb-e2e-", dir=scratch_base) as tmp:
        root = Path(tmp)
        sock = root / "rex.sock"
        endpoint = f"unix://{sock}"
        state_dir = root / "state"
        state_dir.mkdir()
        local_bin = root / ".local/bin"
        local_bin.mkdir(parents=True)
        os.symlink(sidecar_bin, local_bin / "rex-blocks")
        os.symlink(rex_bin, local_bin / "rex")

        init_lua = root / "init.lua"
        init_lua.write_text(
            f'package.path = "{repo_root}/lua/?.lua;" .. package.path\n'
            'require("rex_blocks").setup{}\n'
        )

        # True minimal launchd/systemd environment: PATH=/usr/bin:/bin ONLY.
        min_env = {
            "HOME": str(root),
            "TMPDIR": str(root),
            "USER": os.environ.get("USER", "user"),
            "PATH": "/usr/bin:/bin",
        }
        log_path = root / "server.log"
        server = subprocess.Popen(
            [
                rex_bin,
                "--autostart=false",
                "server",
                "run",
                "--listen",
                endpoint,
                "--state-dir",
                str(state_dir),
                "--restore=false",
                "--config",
                str(init_lua),
                "--log-level",
                "warn",
            ],
            env=min_env,
            stdin=subprocess.DEVNULL,
            stdout=log_path.open("w"),
            stderr=subprocess.STDOUT,
            start_new_session=True,
        )
        try:
            deadline = time.monotonic() + 8
            while not sock.is_socket():
                if server.poll() is not None or time.monotonic() >= deadline:
                    raise RuntimeError(f"server failed to start:\n{log_path.read_text()}")
                time.sleep(0.05)

            def rex_cmd(*args, check=True):
                return subprocess.run(
                    [rex_bin, "-S", endpoint, "--autostart=false", "--timeout=10s", *args],
                    env=min_env,
                    text=True,
                    capture_output=True,
                    check=check,
                    timeout=15,
                )

            status = json.loads(rex_cmd("server", "status", "--json").stdout)
            actual_server = (status["endpoint"], status["pid"], status["api_revision"])
            expected_server = (endpoint, server.pid, int(os.environ.get("REX_BLOCKS_TEST_API", "19")))
            assert actual_server == expected_server, (
                f"unexpected Rex server (endpoint, pid, api_revision): "
                f"expected {expected_server!r}, got {actual_server!r}"
            )
            print(
                f"Rex server endpoint={endpoint} pid={server.pid} "
                f"api_revision={status['api_revision']} PATH={min_env['PATH']}"
            )

            # Set the deterministic prompt only for the Bash process in the origin pane.
            new_res = json.loads(
                rex_cmd(
                    "new",
                    "e2e",
                    "--shell=none",
                    "--json",
                    "--",
                    "/usr/bin/env",
                    "PS1=$ ",
                    "/bin/bash",
                    "--norc",
                    "--noprofile",
                ).stdout
            )
            sid = new_res["session_id"]
            bid = new_res["initial_windows"][0]["block_ids"][0]
            time.sleep(0.4)

            # 1. blocks_pick with no ledger directory yet: resolves ~/.local/bin/rex-blocks under minimal PATH.
            pick_empty = json.loads(
                rex_cmd("do", "blocks_pick", "-s", sid, "-b", bid, "--json").stdout
            )
            assert pick_empty == {"count": 0}, f"unexpected empty blocks_pick: {pick_empty}"
            print("PASS 1/8: blocks_pick (missing ledger, minimal PATH) -> count=0")

            # 1b. blocks_open with no ledger directory yet renders a helpful message and closes cleanly.
            opened_empty = json.loads(
                rex_cmd("do", "blocks_open", "-s", sid, "-b", bid, "--json").stdout
            )
            empty_split_bid = opened_empty["block_id"]
            assert empty_split_bid, f"unexpected empty blocks_open: {opened_empty}"
            time.sleep(0.8)
            empty_cap = rex_cmd("capture", "-s", sid, "-b", empty_split_bid, "--trim").stdout
            assert "No ledger found at" in empty_cap, (
                f"blocks_open did not show missing-ledger guidance:\n{empty_cap}"
            )
            assert "Press q to close" in empty_cap, (
                f"blocks_open missing-ledger view did not mention q to close:\n{empty_cap}"
            )
            rex_cmd("send", "-s", sid, "-b", empty_split_bid, "q")
            time.sleep(0.4)
            print("PASS 1b/8: blocks_open (missing ledger, minimal PATH) -> helpful guidance & clean close")

            # 2. blocks_pick with seeded XDG ledger (~/.local/share/rex-ledger/commands/...).
            ledger_dir = root / ".local/share/rex-ledger/commands"
            ledger_dir.mkdir(parents=True)
            entry = json.dumps(
                {
                    "v": 1,
                    "kind": "command",
                    "id": "e2e.1",
                    "ts": 1796874000000,
                    "dur_ms": 12,
                    "exit": 0,
                    "cmd": "echo e2e-seeded",
                    "cwd": str(root),
                    "session": sid,
                    "block": bid,
                    "actor": "human",
                }
            )
            (ledger_dir / "2026-12-10.jsonl").write_text(entry + "\n")
            pick_seeded = json.loads(
                rex_cmd("do", "blocks_pick", "-s", sid, "-b", bid, "--json").stdout
            )
            assert pick_seeded.get("cancelled") is True and pick_seeded.get("reason") == "no_client", (
                f"unexpected seeded blocks_pick: {pick_seeded}"
            )
            print("PASS 2/8: blocks_pick (seeded ~/.local/share/rex-ledger, minimal PATH) -> reached picker")

            # 3. blocks_open resolves ~/.local/bin/rex-blocks and opens the TUI reading ~/.local/share/rex-ledger.
            opened = json.loads(
                rex_cmd("do", "blocks_open", "-s", sid, "-b", bid, "--json").stdout
            )
            split_bid = opened["block_id"]
            assert split_bid and opened["origin"] == bid, f"unexpected blocks_open: {opened}"
            time.sleep(0.8)
            cap = rex_cmd("capture", "-s", sid, "-b", split_bid, "--trim").stdout
            assert "echo e2e-seeded" in cap, f"blocks_open TUI did not render seeded command:\n{cap}"
            print("PASS 3/8: blocks_open (minimal PATH) -> TUI rendered seeded command from ~/.local/share/rex-ledger")

            # 4. rex-blocks --type-command under minimal PATH resolves ~/.local/bin/rex and types into origin pane.
            type_env = {**min_env, "REX_SERVER": endpoint}
            quoted_command = "echo e2e-typed 'quoted arg'"
            tr = subprocess.run(
                [
                    str(local_bin / "rex-blocks"),
                    "--type-command",
                    quoted_command,
                    "--session",
                    sid,
                    "--origin",
                    bid,
                ],
                env=type_env,
                text=True,
                capture_output=True,
                timeout=15,
            )
            assert tr.returncode == 0, f"--type-command failed: stdout={tr.stdout!r} stderr={tr.stderr!r}"
            origin_cap = rex_cmd("capture", "-s", sid, "-b", bid, "--trim").stdout
            origin_lines = [line for line in origin_cap.splitlines() if line.strip()]
            assert "e2e-typed quoted arg" not in origin_lines, (
                f"origin pane executed the staged command:\n{origin_cap}"
            )
            assert origin_lines[-1:] == [f"$ {quoted_command}"], (
                f"origin pane did not end with the exact staged command:\n{origin_cap}"
            )
            print("PASS 4/8: rex-blocks --type-command (minimal PATH) -> resolved rex & typed quoted command")

            # 5. blocks_open with nonexistent binary fails cleanly instead of returning ok with a dead split.
            missing_binary = "/nonexistent/rex-blocks-missing"
            bad_open = rex_cmd(
                "do", "blocks_open", "-s", sid, "-b", bid, "--json",
                f"binary={missing_binary}",
                check=False,
            )
            assert bad_open.returncode != 0, f"blocks_open should fail on missing binary: {bad_open.stdout}"
            assert f"blocks_open: binary not usable at {missing_binary}" in bad_open.stderr, (
                f"missing blocks_open preflight diagnostic: {bad_open.stderr!r}"
            )
            print("PASS 5/8: blocks_open (missing binary) -> failed cleanly before new_split")

            # 6. Adversarial ledger: non-git dir with spaces & quotes, empty + corrupted lines, --list/--failed/--agent/--limit.
            weird_dir = root / "non git 'dir' with \"quotes\""
            weird_cmds = weird_dir / "commands"
            weird_cmds.mkdir(parents=True)
            (weird_cmds / "2026-12-09.jsonl").write_text("")
            (weird_cmds / "2026-12-10.jsonl").write_text(
                "\n".join([
                    "corrupt-not-json",
                    '{"v":99,"ts":1,"cmd":"future","block":"' + bid + '","session":"' + sid + '"}',
                    json.dumps({"v": 1, "kind": "command", "id": "w.1", "ts": 1796874001000, "dur_ms": 5, "exit": 1, "cmd": "false 'a'", "cwd": str(weird_dir), "session": sid, "block": bid, "actor": "agent"}),
                    json.dumps({"v": 1, "kind": "command", "id": "w.2", "ts": 1796874002000, "dur_ms": 5, "exit": 0, "cmd": "echo 'b'", "cwd": str(weird_dir), "session": sid, "block": bid, "actor": "human"}),
                ]) + "\n"
            )
            tsv = subprocess.run(
                [str(local_bin / "rex-blocks"), "--list", "--session", sid, "--origin", bid, "--ledger", str(weird_dir)],
                env=type_env, text=True, capture_output=True, timeout=10, check=True,
            )
            assert "false 'a'" in tsv.stdout and "echo 'b'" in tsv.stdout, f"unexpected --list output: {tsv.stdout!r}"
            assert "skipped 2 unreadable ledger lines" in tsv.stderr, f"expected skip count in stderr: {tsv.stderr!r}"
            print("PASS 6/8: --list (spaced and quoted Ledger path) -> listed valid rows and skipped two unreadable rows")

            # 7. blocks_pick with --ledger pointing to spaced/quoted dir + failed/agent filters.
            pick_weird = json.loads(
                rex_cmd("do", "blocks_pick", "-s", sid, "-b", bid, "--json", f"ledger={weird_dir}", "failed=true", "agent=true").stdout
            )
            assert pick_weird.get("cancelled") is True and pick_weird.get("reason") == "no_client", f"unexpected pick_weird: {pick_weird}"
            print("PASS 7/8: blocks_pick (explicit Ledger with failed and agent filters) -> reached picker")

            # 8. --type-command rejects control characters and empty commands.
            bad_ctrl = subprocess.run(
                [str(local_bin / "rex-blocks"), "--type-command", "echo\x1bhi", "--session", sid, "--origin", bid],
                env=type_env, text=True, capture_output=True, timeout=10,
            )
            bad_empty = subprocess.run(
                [str(local_bin / "rex-blocks"), "--type-command", "   ", "--session", sid, "--origin", bid],
                env=type_env, text=True, capture_output=True, timeout=10,
            )
            assert bad_ctrl.returncode != 0, "--type-command accepted a control character"
            assert bad_empty.returncode != 0, "--type-command accepted a whitespace-only command"
            print("PASS 8/8: --type-command rejected control-character and whitespace-only commands")

            rex_cmd("kill", sid)
        finally:
            try:
                subprocess.run(
                    [rex_bin, "-S", endpoint, "--autostart=false", "server", "stop"],
                    env=min_env,
                    capture_output=True,
                    timeout=5,
                )
            except Exception:
                pass
            if server.poll() is None:
                os.killpg(server.pid, signal.SIGTERM)
                try:
                    server.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    os.killpg(server.pid, signal.SIGKILL)


def run_amber_bin_test(repo_root: Path, rex_bin: str, sidecar_bin: Path):
    """Verify ~/.local/share/rex/plugins/.amber/bin/rex-blocks resolves under PATH=/usr/bin:/bin."""
    scratch_base = Path(os.environ.get("TMPDIR") or (Path.home() / ".cache/rex-sidecar-e2e"))
    scratch_base.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="rb-amber-e2e-", dir=scratch_base) as tmp:
        root = Path(tmp)
        sock = root / "rex.sock"
        endpoint = f"unix://{sock}"
        state_dir = root / "state"
        state_dir.mkdir()
        amber_bin = root / ".local/share/rex/plugins/.amber/bin"
        amber_bin.mkdir(parents=True)
        os.symlink(sidecar_bin, amber_bin / "rex-blocks")

        init_lua = root / "init.lua"
        init_lua.write_text(
            f'package.path = "{repo_root}/lua/?.lua;" .. package.path\n'
            'require("rex_blocks").setup{}\n'
        )
        min_env = {
            "HOME": str(root),
            "TMPDIR": str(root),
            "USER": os.environ.get("USER", "user"),
            "PATH": "/usr/bin:/bin",
        }
        log_path = root / "server.log"
        server = subprocess.Popen(
            [
                rex_bin,
                "--autostart=false",
                "server",
                "run",
                "--listen",
                endpoint,
                "--state-dir",
                str(state_dir),
                "--restore=false",
                "--config",
                str(init_lua),
                "--log-level",
                "warn",
            ],
            env=min_env,
            stdin=subprocess.DEVNULL,
            stdout=log_path.open("w"),
            stderr=subprocess.STDOUT,
            start_new_session=True,
        )
        try:
            deadline = time.monotonic() + 8
            while not sock.is_socket():
                if server.poll() is not None or time.monotonic() >= deadline:
                    raise RuntimeError(f"amber server failed to start:\n{log_path.read_text()}")
                time.sleep(0.05)

            def rex_cmd(*args):
                return subprocess.run(
                    [rex_bin, "-S", endpoint, "--autostart=false", "--timeout=10s", *args],
                    env=min_env,
                    text=True,
                    capture_output=True,
                    check=True,
                    timeout=15,
                )

            new_res = json.loads(
                rex_cmd("new", "amber-e2e", "--shell=none", "--json", "--", "/bin/sh").stdout
            )
            sid = new_res["session_id"]
            bid = new_res["initial_windows"][0]["block_ids"][0]
            pick_res = json.loads(rex_cmd("do", "blocks_pick", "-s", sid, "-b", bid, "--json").stdout)
            assert pick_res == {"count": 0}, f"unexpected amber blocks_pick: {pick_res}"
            print("PASS 9/9: blocks_pick (~/.local/share/rex/plugins/.amber/bin, minimal PATH) -> count=0")
            rex_cmd("kill", sid)
        finally:
            try:
                subprocess.run(
                    [rex_bin, "-S", endpoint, "--autostart=false", "server", "stop"],
                    env=min_env,
                    capture_output=True,
                    timeout=5,
                )
            except Exception:
                pass
            if server.poll() is None:
                os.killpg(server.pid, signal.SIGTERM)
                try:
                    server.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    os.killpg(server.pid, signal.SIGKILL)


if __name__ == "__main__":
    for signum in (signal.SIGTERM, signal.SIGINT, signal.SIGHUP):
        signal.signal(signum, interrupted)
    repo_root = Path(__file__).resolve().parent.parent
    rex_bin = find_rex()
    sidecar_bin = find_sidecar(repo_root)
    run_test(repo_root, rex_bin, sidecar_bin)
    run_amber_bin_test(repo_root, rex_bin, sidecar_bin)
