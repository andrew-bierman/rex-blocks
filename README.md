# rex-blocks

Warp-style command blocks for [Rex](https://www.superlogical.com/rex/docs/), shown in a small terminal UI next to the pane they describe.

The installer skips the misversioned v0.2.0 release (Cargo 0.1.0) by default. While that exact tag is newest, it selects [the verified build](https://github.com/andrew-bierman/rex-blocks/commit/a7a9bb2ccb8e4044b0db54d5be6b8411267826e4). Explicit `REF` pins still take precedence.

## Why

Rex draws its own panes and plugins cannot draw into them. To browse a pane's command history as blocks (command, cwd, exit code, duration, output), the view has to be its own program in a split. rex-blocks is that program. It reads command history from [rex-ledger](https://github.com/andrew-bierman/rex-ledger).

## Install

Use Linux with Rex `1.0.1+` (API revision `>= 31`; Amber's CLI requires Rex API revision `>= 18`), Git, and [mise](https://mise.jdx.dev) for the pinned Rust toolchain. Install [rex-ledger](https://github.com/andrew-bierman/rex-ledger) and enable its shell hook to record the commands you want to browse.

Install with [Amber](https://github.com/rawnly/amber) (recommended):

```sh
amber install andrew-bierman/rex-blocks
```

Add the plugin spec to `~/.config/rex/init.lua` (specify `main = "rex_blocks"` because the Lua module name differs from the repository name, and `build` so Amber installs the Rust sidecar into `$AMBER_PREFIX`):

```lua
local amber = dofile(os.getenv("HOME") .. "/.local/share/rex/amber/amber.lua")

amber.setup({
  plugins = {
    {
      "andrew-bierman/rex-blocks",
      main = "rex_blocks",
      -- version = "^0.2.0",
      build = 'cargo build --release --locked && mkdir -p "$AMBER_PREFIX/bin" && cp target/release/rex-blocks "$AMBER_PREFIX/bin/rex-blocks"',
      opts = {
        ledger = "~/.local/share/rex-ledger",
        bind   = "ctrl+b>B",   -- optional
      },
    },
  },
})
```

If you installed Amber with Homebrew, replace the `dofile` path with the path printed by `brew info amber-rex` (for example `/opt/homebrew/opt/amber-rex/libexec/amber.lua`). If your `init.lua` already loads `amber` earlier, omit the `local amber = ...` line.

<details>
<summary>Alternative: install.sh</summary>

Add `~/.local/bin` to your `PATH` to run the installed sidecar from a shell.

One command clones the latest release into `~/.config/rex/plugins/rex-blocks`, builds and installs the sidecar with mise (skipped, with the commands printed, when mise is missing), warns if rex-ledger or `~/.local/bin` on `PATH` is missing, and prints the `init.lua` snippet. It does not edit `init.lua`.

```sh
curl -fsSL https://raw.githubusercontent.com/andrew-bierman/rex-blocks/main/install.sh | bash
```

From a local clone, you can also run `bash install.sh`. Re-running updates the plugin. Pin a version with `REF=v0.1.0 bash install.sh`, skip the Rust build with `NO_BUILD=1`, and use another Rex config directory with `REX_CONFIG_DIR=...`.

</details>

<details>
<summary>Manual install</summary>

```sh
git clone https://github.com/andrew-bierman/rex-blocks ~/.config/rex/plugins/rex-blocks
cd ~/.config/rex/plugins/rex-blocks
mise trust
mise install
mise run install    # builds and copies rex-blocks to ~/.local/bin
```

</details>

Run `rex-blocks --version` to check the installed binary. Run `git rev-parse --short HEAD` in the clone to identify that source build and its Lua plugin.

Add this to `~/.config/rex/init.lua`. The install does not edit it for you.

```lua
package.path = os.getenv("HOME") .. "/.config/rex/plugins/rex-blocks/lua/?.lua;" .. package.path
require("rex_blocks").setup{
  binary = os.getenv("HOME") .. "/.local/bin/rex-blocks",
  ledger = "~/.local/share/rex-ledger",
  bind   = "ctrl+b>B",   -- optional
}
```

Reload the config and check that the actions exist:

```sh
rex config check     # checks your real init.lua, so run it after pasting the snippet
rex config reload    # makes the running server read it again
rex actions | grep blocks
```

`rex actions` should list `blocks_open` and `blocks_pick`. Until the config is reloaded (or the server restarted), `rex do blocks_open` fails with `no action named "blocks_open"`.

## Quick start

In a Rex pane:

1. Run a few commands in the pane, with rex-ledger recording. Check that it is: `ls ~/.local/share/rex-ledger/commands/` should list a file for today.
2. Open the palette and run "Blocks: Open for This Pane" (or press the key you bound). A split opens with that pane's blocks.
3. `j`/`k` to move, `Enter` to expand a block, `y` to copy its output, `r` to re-run it in the origin pane, `q` to quit.

The split is empty until rex-ledger has recorded commands in that pane. With no readable commands it shows `No readable commands for this pane`. If the split shows `rex-blocks: not found`, set `binary` to an absolute path.

To try the list without opening a split, run it over the sample ledger in this repo. Run it from the clone directory, because the ledger path is relative. Columns: exit, duration, actor, cwd, command.

```sh
cd ~/.config/rex/plugins/rex-blocks
rex-blocks --list --origin block:01-origin --session session:01 --ledger fixtures/ledger.jsonl
```

```text
0	200ms	unknown	/work/proj	git status
101	4.5s	human	/work/proj	cargo test
0	1.0s	agent	/work/proj	rg TODO src
1	100ms	unknown	/work/proj	false
?	-	human	/work/proj	sleep 100
2	2.0s	agent	/work/proj	npm run build
0	500ms	unknown	/work/proj	echo done
```

This is real output from the sample data, not from a live session. The `sleep 100` row has no exit code because it had not finished. The sample file has one bad line on purpose, so the command also prints `rex-blocks: skipped 1 unreadable ledger lines` to stderr. That message is expected.

## Actions and flags

Actions (registered by the Lua side):

| Action | Args | Does |
| --- | --- | --- |
| `blocks_open` | `block?`, `binary?`, `ledger?`, `focus?` | Splits next to the pane and starts the sidecar for that pane. `block` overrides the current pane. |
| `blocks_pick` | `block?`, `ledger?`, `failed?`, `agent?` | Palette list of the pane's recent commands. The choice is typed at the prompt without Enter. Needs no sidecar. |

Run one from the CLI with `rex do blocks_open -s SESSION -b BLOCK`.

Sidecar flags: `rex-blocks --origin BLOCK --session SESSION [--ledger PATH] [--capture-format text|vt|html] [--wl-copy] [--rex PATH]`. `--list [--failed] [--agent]` prints blocks as tab-separated text and exits. `REX_BLOCKS_ORIGIN`, `REX_SESSION`, `REX_BLOCKS_LEDGER` and `REX_BLOCKS_REX` are read as defaults.

Keys:

| Key | List | Expanded block |
| --- | --- | --- |
| `j` `k` / arrows, `g` `G`, PgUp/PgDn | move | scroll |
| `Enter` `l` / `Esc` `h` | expand | back |
| `Tab` | | switch ledger snippet / live capture |
| `/` | fuzzy filter (Enter keeps, Esc clears) | |
| `f` `a` `m` | toggle failed / agent / starred only | |
| `b` | star / unstar | same |
| `y` / `Y` | copy output / copy command | same |
| `r` | re-run in origin pane (asks `y` or Enter) | same |
| `o` | focus origin pane, stay open | same |
| `q` | quit and focus origin pane | same |

Stars are stored in `~/.local/share/rex-blocks/bookmarks.json`.

## Configuration

Options for `setup{}`:

| Option | Default | Meaning |
| --- | --- | --- |
| `binary` | `"rex-blocks"` | Sidecar executable. Use an absolute path; the split's shell may not share your `PATH`. |
| `ledger` | `$REX_LEDGER_DIR`, else `~/.local/share/rex-ledger` | Ledger directory (daily `commands/YYYY-MM-DD.jsonl`) or one JSONL file. `~` is allowed. |
| `direction`, `side`, `ratio` | `horizontal`, `after`, `0.5` | Split placement (`rex.session.new_split`). |
| `capture_format` | `text` | Format when copying a live capture: `text`, `vt`, `html`. `vt` and `html` copy the whole pane. |
| `wl_copy` | `false` | Also copy with `wl-copy` (same-host Wayland only). |
| `bind` | none | Key bound to `blocks_open`. |
| `pick_limit` | `500` | Most recent commands `blocks_pick` shows. It runs `rex-blocks --list --json`, so `binary` must be set. |

## How it works

The sidecar tails the ledger (inotify plus a 1 s polling fallback) and shows the entries for one origin pane. Output comes from the ledger snippet when there is one. Otherwise it slices a `rex capture` of the pane, which is a heuristic and is labelled as one. Copy uses OSC 52. Re-run types the command at the prompt, reads the line back, and presses Enter only if the line is exactly the empty prompt plus the command.

Details: [docs/DESIGN.md](docs/DESIGN.md), [docs/LEDGER-SCHEMA.md](docs/LEDGER-SCHEMA.md).

## Verify

Standard verification targets via `mise`:

- `mise run test`: Rust unit tests.
- `mise run check`: `cargo fmt --check`, `cargo clippy`, and `cargo test`.
- `mise run lua-check`: validate the Lua entrypoint with `rex config check tests/config.lua`.
- `mise run lua-test`: run `tests/lua_unit.lua` against the built binary (requires `rex` on `PATH`).
- `mise run install-test`: run `install.sh` into a throwaway config dir with `NO_BUILD=1` (no Rust build) and check it is idempotent and leaves `init.lua` alone.
- `mise run smoke`: standard live compatibility verify target. Builds the release `rex-blocks` binary and runs `scripts/smoke.sh`.
  - Prerequisites: `rex` on `PATH` and a running Rex server.
  - Isolation guarantees: runs in a throwaway headless session (`polish-rex-blocks`), kills only that session on exit, isolates `XDG_CACHE_HOME`, `XDG_DATA_HOME`, and `TMPDIR` to a per-run directory, and uses a fake `wl-copy` shim so the real clipboard and user sessions/bookmarks are untouched.

## Limitations and untested

Tested:

- Unit tests (`mise run test`), including a 50k-entry load, day rollover and fixtures of real hook output.
- `mise run smoke` (`scripts/smoke.sh`), which runs against a live Rex server in a throwaway session labelled `polish-rex-blocks`. It is not part of `mise run test`, and no CI runs it. It covers open via the Lua action, list, live tail, live capture, filters, stars, re-run, re-run with half-typed input, busy refusal, jump and quit.
- `rex config check` (`mise run lua-check`), and `mise run lua-test` (`rex do tests/lua_unit.lua`), which runs the real binary over the fixtures.

Untested:

- `blocks_pick`'s `rex.ui.pick` prompt, its failure logging and its `write` typing. `rex do` would pop a prompt on a live Rex app. Only its item builder and argv were run, over the real binary's `--list --json` output.
- Whether a real Rex client writes OSC 52 to the system clipboard. The server emits a `clipboard_written` event, but no client was attached to confirm. A Mac client attached over Tailscale may behave differently from a local one.
- The `wl-copy` fallback. Testing it would overwrite the real clipboard, and it only reaches the server host's clipboard.
- That `rex focus` visibly moves focus in a client. The calls succeed, but the tests were headless.
- Alignment with rex-ledger's final design. Only its hook exists as a reference, and the adapter reads the hook's real output.
- zsh. The hook was exercised in interactive bash only.
- Re-run's read-back check relies on the screen showing the typed line. It was tested with one prompt (two lines, right-aligned symbol) in one shell.
- Live macOS and Windows integration. The Mac arm64 build, unit tests, and Rex config check passed.

Known limits:

- The rex-ledger hook records no output snippet, so blocks show no output preview. Enter opens a live capture instead. Its `actor` is `human` unless an agent env var is set, which is an assumption, not a measurement.
- Live capture cannot isolate one command. A line counts as the command's only when it ends with the command after a prompt symbol (`$`, `%`, `>`, `❯`). Otherwise the view says the command was not found. Repeated commands are labelled and the last one is shown. It is wrong for multi-line commands and for prompts whose symbol is a plain word. It is unavailable in the alternate screen (`less`, editors) or after the pane closes. Scrollback is about 64 MiB (about 100k lines).
- One pane's blocks per sidecar. There is no cross-pane view.
- Re-run uses the pane's current directory, not the recorded `cwd`. The confirm prompt says so. Vi mode, wrapped or very long commands, right-side prompts, control characters, newlines and commands the ledger marks truncated are refused.
- Ledger entries cleared by truncation stay on screen until the sidecar restarts.
- A crashed writer's unterminated fragment is counted as lost and never timed out. A rewrite that leaves the 64 bytes before the read offset identical is not detected.
- Lines that cannot be read are counted in the header. Entries are capped at 20,000, and the header says when older history was not loaded.

## Related projects

- [rex-ledger](https://github.com/andrew-bierman/rex-ledger): records every command with cwd, exit code and duration. rex-blocks reads its data.
- [rex-composer](https://github.com/andrew-bierman/rex-composer): a multi-line command composer in a split below your pane.
- [rex-status](https://github.com/andrew-bierman/rex-status): progress, blocked and done markers for long-running tools in your Rex tab.
- [rex-worktree-ops](https://github.com/andrew-bierman/rex-worktree-ops): per-worktree runtime isolation (ports, databases) for Rex.
- [rex-fleet](https://github.com/andrew-bierman/rex-fleet): run one command on many Rex hosts and report each result.
- [rex-markdown](https://github.com/andrew-bierman/rex-markdown): read your repo's Markdown in a pane and watch it update.

## License

GPL-3.0-or-later. See [LICENSE](LICENSE). Forks are welcome; derivative works must remain open source under the same license.


### Fresh Ledger compatibility check

After building the sidecar, run
`python3 -I tests/fresh-ledger.py target/debug/rex-blocks /path/to/rex-ledger/hooks/ledger.sh`
with Bash 5 on PATH. The check sources the supplied Ledger hook in temporary
interactive Bash processes and verifies that Blocks reads the fresh daily
JSONL directory, scopes rows to the requested pane, filters failed commands
and finds a newly appended row. The fixture uses synthetic pane and session
IDs and sends no commands to Rex.
