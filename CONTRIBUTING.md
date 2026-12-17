# Verify and Development

Standard verification targets via `mise`:

- `mise run test`: Rust unit tests.
- `mise run check`: `cargo fmt --check`, `cargo clippy`, and `cargo test`.
- `mise run lua-check`: validate the Lua entrypoint with `rex config check tests/config.lua`.
- `mise run lua-test`: run `tests/lua_unit.lua` against the built binary (requires `rex` on `PATH`).
- `mise run install-test`: run `install.sh` into a throwaway config dir with `NO_BUILD=1` (no Rust build) and check it is idempotent and leaves `init.lua` alone.
- `mise run smoke`: standard live compatibility verify target. Builds the release `rex-blocks` binary and runs `scripts/smoke.sh`.
  - Prerequisites: `rex` on `PATH` and a running Rex server.
  - Isolation guarantees: runs in a throwaway headless session (`polish-rex-blocks`), kills only that session on exit, isolates `XDG_CACHE_HOME`, `XDG_DATA_HOME`, and `TMPDIR` to a per-run directory, and uses a fake `wl-copy` shim so the real clipboard and user sessions/bookmarks are untouched.

## Fresh Ledger compatibility check

After building the sidecar, run `python3 -I tests/fresh-ledger.py target/debug/rex-blocks /path/to/rex-ledger/hooks/ledger.sh` with Bash 5 on PATH. The check sources the supplied Ledger hook in temporary interactive Bash processes and verifies that Blocks reads the fresh daily JSONL directory, scopes rows to the requested pane, filters failed commands and finds a newly appended row. The fixture uses synthetic pane and session IDs and sends no commands to Rex.
