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

            # Create an origin pane with a deterministic bash prompt (works without login wrapper).
            shell = "/bin/bash" if Path("/bin/bash").is_file() else "/bin/sh"
            new_res = json.loads(
                rex_cmd(
                    "new",
                    "e2e",
                    "--shell=none",
                    "--env",
                    "PS1=$ ",
                    "--json",
                    "--",
                    shell,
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
            print("PASS 1/4: blocks_pick (missing ledger, minimal PATH) -> count=0")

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
            print("PASS 2/4: blocks_pick (seeded ~/.local/share/rex-ledger, minimal PATH) -> reached picker")

            # 3. blocks_open resolves ~/.local/bin/rex-blocks and opens the TUI reading ~/.local/share/rex-ledger.
            opened = json.loads(
                rex_cmd("do", "blocks_open", "-s", sid, "-b", bid, "--json").stdout
            )
            split_bid = opened["block_id"]
            assert split_bid and opened["origin"] == bid, f"unexpected blocks_open: {opened}"
            time.sleep(0.8)
            cap = rex_cmd("capture", "-s", sid, "-b", split_bid, "--trim").stdout
            assert "echo e2e-seeded" in cap, f"blocks_open TUI did not render seeded command:\n{cap}"
            print("PASS 3/4: blocks_open (minimal PATH) -> TUI rendered seeded command from ~/.local/share/rex-ledger")

            # 4. rex-blocks --type-command under minimal PATH resolves ~/.local/bin/rex and types into origin pane.
            type_env = {**min_env, "REX_SERVER": endpoint}
            tr = subprocess.run(
                [
                    str(local_bin / "rex-blocks"),
                    "--type-command",
                    "echo e2e-typed",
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
            assert "echo e2e-typed" in origin_cap, f"origin pane missing typed command:\n{origin_cap}"
            print("PASS 4/4: rex-blocks --type-command (minimal PATH) -> resolved rex & typed command")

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
    repo_root = Path(__file__).resolve().parent.parent
    run_test(repo_root, find_rex(), find_sidecar(repo_root))
