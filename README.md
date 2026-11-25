# rex-blocks

Warp-style command **blocks** for [Rex](https://www.superlogical.com/rex/docs/), as a keyboard-driven view over
ledger data. Rex draws its own panes and plugins cannot draw into them, so
rex-blocks is a small Rust TUI **sidecar** opened in a split next to a pane.

It lists that pane's commands as blocks (command, cwd, exit code, duration,
human/agent, output snippet), and lets you expand a block, copy its output or
command, re-run it into the origin pane (with confirmation), star blocks, filter
(failed only, agent only, starred only, fuzzy text) and jump back to the origin
pane. A second action, `blocks_pick`, is a palette-only fallback that needs no
sidecar.

Status: working against Rex 0.1.0-preview.22 (API revision 19). Read
[Limitations](#limitations-and-untested) before relying on it.

## Install

Requires Rust via [mise](https://mise.jdx.dev) (pinned in `mise.toml`) and `rex` on `PATH`.

```sh
mise run build      # target/release/rex-blocks
mise run install    # copies it to ~/.local/bin (cargo install --root ~/.local)
```

Then load the Lua side from your Rex config (`~/.config/rex/init.lua`):

```lua
package.path = os.getenv("HOME") .. "/Code/rex-blocks/lua/?.lua;" .. package.path
require("rex_blocks").setup{
  binary = os.getenv("HOME") .. "/.local/bin/rex-blocks",
  ledger = "~/.local/share/rex-ledger",   -- the rex-ledger data dir (daily files in commands/)
  bind   = "ctrl+b>B",   -- optional key for blocks_open
}
```

Run `rex config check` to validate. The actions then appear in the command
palette as "Blocks: Open for This Pane" and "Blocks: Pick a Command", or from the
CLI: `rex do blocks_open -s SESSION -b BLOCK`.

### `setup{}` options

| Option | Default | Meaning |
| --- | --- | --- |
| `binary` | `"rex-blocks"` | Sidecar executable. Use an absolute path; the split's shell may not share your `PATH`. |
| `ledger` | `$REX_LEDGER_DIR`, else `~/.local/share/rex-ledger` | Ledger directory (daily `commands/YYYY-MM-DD.jsonl`) or one JSONL file (`~` allowed). |
| `direction`, `side`, `ratio` | `horizontal`, `after`, `0.5` | Split placement (`rex.session.new_split`). |
| `capture_format` | `text` | Format when copying a live capture: `text`, `vt`, `html`. vt/html copy the whole pane. |
| `wl_copy` | `false` | Also copy with `wl-copy` (same-host Wayland only). |
| `bind` | none | Key bound to `blocks_open` at config load. |
| `pick_limit` | `500` | Most recent commands `blocks_pick` shows (it runs `rex-blocks --list --json`, so `binary` must be set). |

### Actions

| Action | Args | Does |
| --- | --- | --- |
| `blocks_open` | `block?`, `binary?`, `ledger?`, `focus?` | Splits next to the pane and starts the sidecar with the pane's block id. `block` overrides `ctx.block_id`. |
| `blocks_pick` | `block?`, `ledger?`, `failed?`, `agent?` | Palette list of the pane's recent commands; the choice is typed at the prompt **without Enter**. |

### Sidecar flags

`rex-blocks --origin BLOCK --session SESSION [--ledger PATH] [--capture-format text|vt|html] [--wl-copy] [--rex PATH]`.
`--list [--failed] [--agent]` prints blocks as tab-separated text and exits.
`REX_BLOCKS_ORIGIN`, `REX_SESSION`, `REX_BLOCKS_LEDGER`, `REX_BLOCKS_REX` are read as defaults.

## Keys

| Key | List | Expanded block |
| --- | --- | --- |
| `j` `k` / arrows, `g` `G`, PgUp/PgDn | move | scroll |
| `Enter` `l` / `Esc` `h` | expand | back |
| `Tab` | | switch ledger snippet / live capture |
| `/` | fuzzy filter (Enter keep, Esc clear) | |
| `f` `a` `m` | toggle failed / agent / starred-only | |
| `b` | star / unstar | same |
| `y` / `Y` | copy output / copy command | same |
| `r` | re-run in origin pane (asks `y/Enter` to confirm) | same |
| `o` | focus origin pane, stay open | same |
| `q` | quit and focus origin pane | same |

Stars are stored in `~/.local/share/rex-blocks/bookmarks.json`.

## How it behaves

- **Live tail.** The ledger (a directory of day files, or one file) is tailed with
  `notify` (inotify) plus a 1 s polling fallback; only complete lines are parsed, so a
  half-written append is never misread. A new day file is picked up when it appears.
  Truncation, replacement or an in-place rewrite restarts the read. Lines that cannot be
  read are counted and shown in the header (`N lines skipped`); entries are capped at
  20,000 and the header says when older history was not loaded.
- **Output.** The ledger snippet is the source of truth. If an entry has none,
  Enter opens a *live capture*: `rex capture` of the origin pane, sliced after the
  last line ending in the command. This is a heuristic and is labelled as such.
- **Copy.** OSC 52 to the sidecar's stdout; the status line says exactly what was
  sent.
- **Re-run.** Confirm (the prompt names the recorded cwd and says the command runs in
  the pane's *current* directory), then `process` is checked (shell must be the
  foreground process). `process` cannot see half-typed text, so the prompt line is
  cleared (ctrl+e, ctrl+u), the command is typed *without* Enter, the prompt line is
  read back, and Enter is sent only if it is exactly the empty prompt plus the command.
  Otherwise the line is cleared and the re-run refused (vi mode, wrapped or very long
  commands and right-side prompts are refused this way). Commands with control
  characters or newlines, and commands the ledger marks truncated, are refused.

## Limitations and UNTESTED

Tested: unit tests (`mise run test`, 58, including a 50k-entry load, day rollover and the hook-shape fixtures), `scripts/smoke.sh` against the live
server in a throwaway `polish-rex-blocks` session (open via the Lua action, list,
live tail, live capture, filters, stars, re-run, re-run with half-typed input, busy
refusal, jump, quit),
`rex config check`, and `rex do tests/lua_unit.lua` (which runs the real binary over the
fixtures, including the hook-shape ones).

**UNTESTED** (be honest about these):

- `blocks_pick`'s `rex.ui.pick` prompt, its failure-reason logging and its `block.method`
  `write` typing: `rex do` would pop a prompt on a live Rex app. No end-to-end run exists.
  Only its item builder and argv were run, over the real binary's `--list --json` output.
- Whether a real Rex client writes OSC 52 to the system clipboard. The server emits a
  `clipboard_written` event (observed), but no client was attached to confirm. A Mac
  client attached over Tailscale may handle it differently from a local one.
- `wl-copy` fallback (testing would clobber the real clipboard; and it only reaches
  the server host's clipboard).
- That `rex focus` visibly moves focus in a client (calls succeed; headless).
- Alignment with rex-ledger's final design: only the hook (`hooks/ledger.sh`) exists, and
  `docs/DESIGN.md` there is still absent. The adapter reads the hook's real output; see
  [docs/LEDGER-SCHEMA.md](docs/LEDGER-SCHEMA.md).
- The hook was exercised in an interactive bash only; zsh output was not seen here.
- Re-run's read-back check relies on the screen showing the typed line; it was tested
  with one prompt (two-line, right-aligned symbol) in one shell.

Known limits:

- The rex-ledger hook records no output snippet, so blocks show no output preview
  (Enter opens a live capture instead). Its `actor` is `human` unless an agent env var
  is set, which is an assumption, not a measurement.
- Live capture cannot isolate one command. A line counts as the command's only when
  it ends with the command after a prompt symbol (`$`, `%`, `>`, `❯`, ...); otherwise the
  view says the command was not found. Repeated commands are labelled and the last one
  is shown. It is wrong for multi-line commands and prompts whose symbol is a plain word, and unavailable in alternate screen
  (`less`, editors) or after the pane closes. Scrollback is ~64 MiB (~100k lines).
- Only one pane's blocks are shown per sidecar; no cross-pane view yet.
- On re-run the command runs in the pane's *current* directory, not the recorded `cwd`
  (the confirm prompt says so).
- Ledger entries cleared by truncation stay on screen until the sidecar restarts.
- A crashed writer's unterminated fragment is counted as lost and never timed out; a
  rewrite that leaves the 64 bytes before the read offset identical is not detected.

## Rex docs used

- [Custom Actions](https://www.superlogical.com/rex/docs/customize/actions.md): `rex.action`, `args`, `ctx`, `rex.ui.pick`, 30 s limit
- [Configuration File](https://www.superlogical.com/rex/docs/customize/config.md): `require`, load-time vs later
- [Lua Scripts](https://www.superlogical.com/rex/docs/automate/lua-scripts.md): `rex.session.new_split`, `rex.json`
- [Lua API reference](https://www.superlogical.com/rex/docs/reference/lua.md): `rex.call`, `rex.block.call`, `rex.log`, `rex.bind`
- [Server API](https://www.superlogical.com/rex/docs/reference/api.md): `block.method`
- [CLI](https://www.superlogical.com/rex/docs/reference/cli.md): `rex capture`, `rex focus`, `rex block call`, `rex do`, `rex config check`

More: [docs/DESIGN.md](docs/DESIGN.md), [docs/LEDGER-SCHEMA.md](docs/LEDGER-SCHEMA.md).

## License

GPL-3.0-only (SPDX: `GPL-3.0-only`). See [LICENSE](LICENSE).
