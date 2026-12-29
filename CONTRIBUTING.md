# Contributing to rex-blocks

Thank you for contributing to `rex-blocks`. This guide covers local development setup, worktree workflow, verification targets across Rust, Lua, and PixelGUI, and pull request conventions.

## Prerequisites

- **Rust toolchain**: pinned in `rust-toolchain.toml` and `mise.toml` (Rust `1.96.1` with `rustfmt` and `clippy`). Verify pin alignment with `bash tests/toolchain-pin.sh`.
- **mise** (recommended): manages tool versions, sets `TMPDIR=$HOME/.cache/rex-blocks/tmp` (avoiding RAM-backed `/tmp`), and exposes standard verification tasks.
- **Rex CLI**: `rex` (`1.0.1+`, API revision 31 in CI) on `PATH` for Lua config checks, Lua unit tests, smoke tests, and E2E suites.
- **Lua tooling**: `luacheck` (used in CI on `init.lua lua tests`) and `luajit` (for standalone `tests/lua_unit.lua` in PixelGUI CI).
- **Python 3** and **Bash 5**: required for E2E harnesses (`tests/*.py`) and Fresh Ledger compatibility checks.
- **Bun** (for PixelGUI work only): required to build and test `packages/rex-blocks-pixel-web` and `packages/rex-blocks-pixel`.

## Local Development Setup

Use a dedicated git worktree rather than editing a live checkout directly:

```sh
git fetch origin
git worktree add -b feat/your-topic ../rex-blocks.worktrees/your-topic origin/main
cd ../rex-blocks.worktrees/your-topic
mkdir -p "$HOME/.cache/rex-blocks/tmp"
export TMPDIR="$HOME/.cache/rex-blocks/tmp"
```

Keep `TMPDIR` on disk (`~/.cache/rex-blocks/tmp`, configured automatically by `mise.toml`). Unix socket paths in isolated Rex tests also require a short `TMPDIR` path.

## Verify and Development

Standard verification targets via `mise`:

- `mise run build`: compile the release `rex-blocks` sidecar (`cargo build --locked --release`).
- `mise run test`: Rust unit tests (`cargo test --locked`).
- `mise run check`: `cargo fmt --all -- --check`, `cargo clippy --locked --all-targets -- -D warnings`, and `cargo test --locked`.
- `mise run lua-check`: validate the Lua entrypoint with `REX_BLOCKS_DIR=$PWD rex config check tests/config.lua`.
- `mise run lua-test`: build the debug binary and run `REX_BLOCKS_DIR=$PWD rex do tests/lua_unit.lua` against the built binary (requires `rex` on `PATH`).
- `mise run install-test`: run `bash tests/install.sh`, exercising `install.sh` in a throwaway config dir with `NO_BUILD=1` (no Rust build) and verifying idempotence and untouched `init.lua`.
- `mise run smoke`: standard live compatibility verify target. Builds the release `rex-blocks` binary and runs `scripts/smoke.sh`.
  - Prerequisites: `rex` on `PATH` and a running Rex server.
  - Isolation guarantees: runs in a throwaway headless session (`polish-rex-blocks`), kills only that session on exit, isolates `XDG_CACHE_HOME`, `XDG_DATA_HOME`, and `TMPDIR` to a per-run directory, and uses a fake `wl-copy` shim so the real clipboard and user sessions/bookmarks are untouched.
- `scripts/e2e` (`mise run e2e`): the real-Rex suite CI runs on every PR and push to `main`, on Rex 1.0.1 (API 31). Each harness starts its own disposable Rex server, so none of them touches yours. It needs `rex`, `cargo`, and network access (the Amber check installs from GitHub):
  - Amber `setup(opts, ctx)` idempotency and action metadata schema check (`rex config check --json`).
  - `python3 -I tests/tui_pty_e2e.py`: real PTY driving of the TUI with a fake `rex` shim (signals, stalled `rex`, corrupt/symlinked bookmarks, live copy, late ledger rows).
  - `python3 -I tests/e2e_rex.py`: fast all-in-one check to run alone after `cargo build --locked` (config check, Lua unit script, pane targeting, re-run, and `scripts/smoke.sh` inside one isolated server).
  - `REX_BLOCKS_TEST_API=31 python3 -I tests/minimal-path-e2e.py`: verifies bare binary resolution under `PATH=/usr/bin:/bin`.
  - `python3 -I tests/amber-readme-e2e.py`: verifies the README Amber plugin specification end-to-end.
- `luacheck init.lua lua tests`: Lua static lint, also run by `.github/workflows/ci.yml`.
- `bash tests/toolchain-pin.sh`: ensures `rust-toolchain.toml`, `mise.toml`, and `.github/workflows/ci.yml` agree on the pinned Rust version.

### PixelGUI Development (`packages/rex-blocks-pixel*`)

Matches `.github/workflows/pixel-ui.yml`:

```sh
# 1. Web bundle + frontend tests
cd packages/rex-blocks-pixel-web
bun install --frozen-lockfile
bun run build
bun test

# 2. PixelGUI CLI/server typecheck, standalone build, and tests
cd ../rex-blocks-pixel
bun install --frozen-lockfile --ignore-scripts
bun run typecheck
bun run build
bun test

# 3. Standalone Lua unit tests via LuaJIT
cd ../..
luajit tests/lua_unit.lua
```

To inspect the loopback server directly without Electron:

```sh
./packages/rex-blocks-pixel/dist/rex-blocks-pixel serve \
  --session session:01 --origin block:01-origin --ledger fixtures/ledger.jsonl
```

### Testing with Amber Locally

To test a local checkout against Rex without publishing a tag, point `package.path` at your worktree or run the Amber compatibility check in `scripts/e2e`:

```lua
package.path = "/abs/path/to/rex-blocks/lua/?.lua;" .. package.path
require("rex_blocks").setup({
  binary = "/abs/path/to/rex-blocks/target/debug/rex-blocks",
  ledger = "~/.local/share/rex-ledger",
})
```

Verify the config before reloading:

```sh
rex config check /path/to/test-init.lua --json
```

### Fresh Ledger Compatibility Check

After building the sidecar, run:

```sh
python3 -I tests/fresh-ledger.py target/debug/rex-blocks /path/to/rex-ledger/hooks/ledger.sh
```

with Bash 5 on `PATH`. The check sources the supplied `rex-ledger` hook in temporary interactive Bash processes and verifies that Blocks reads the fresh daily JSONL directory, scopes rows to the requested pane, filters failed commands, and finds a newly appended row. The fixture uses synthetic pane and session IDs and sends no commands to Rex.

## Coding Conventions

- **Single schema boundary**: all Rust ledger parsing lives in `src/ledger.rs` (`parse_line_ex`), and PixelGUI parsing mirrors the exact same invariants in `packages/rex-blocks-pixel/src/ledger.ts`. Update both whenever schema rules or unsafe-character lists change.
- **Pure state core**: keep UI logic in `src/app.rs` pure (returning `Effect`s) so behavior stays unit-testable without a PTY or Rex server.
- **Safety invariants**: never relax command-rerun guards (`is_unsafe_char`, `cmd_inexact`, `looks_like_empty_prompt`, `typed_matches`, `pane_state_from`) or loopback/token checks in `packages/rex-blocks-pixel/src/server.ts` without corresponding regression tests.
- **Documentation**: keep `docs/REFERENCE.md`, `docs/LIMITATIONS.md`, `docs/LEDGER-SCHEMA.md`, and `ARCHITECTURE.md` aligned with code changes.

## Commit and Pull Request Guidelines

- Keep commits small, focused, and written in imperative mood prefixed with a Gitmoji (for example, `🐛 fix(ledger): ...`, `✨ feat(ui): ...`, `📝 docs: ...`).
- Commit subjects drive automated semantic versioning on `main` (see [Releasing](#releasing)): features or breaking changes bump minor, fixes bump patch, and docs/tests/CI-only commits do not cut a release.
- Never manually bump `version = "0.0.0"` in `Cargo.toml` or `Cargo.lock` on branches.
- Open PRs against `main` with a concise summary of the change and the exact verification commands run.

## Releasing

Version tagging and GitHub Releases are automated by `.github/workflows/version.yml` and `.github/workflows/release.yml` once CI (`ci.yml`) and PixelGUI (`pixel-ui.yml`) pass on `main`. See [docs/RELEASING.md](docs/RELEASING.md) for the full release proof and rollback procedure.
