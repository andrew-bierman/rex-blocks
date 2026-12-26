# Reference

## Actions and flags

Actions (registered by the Lua side):

| Action | Args | Does |
| --- | --- | --- |
| `blocks_open` | `block?`, `binary?`, `bin?`, `renderer?`, `placement?`, `theme?`, `ledger?`, `focus?` | Splits next to the pane and starts the sidecar for that pane. `block` overrides the current pane; it must be in the session the action runs in (`-s`). |
| `blocks_pick` | `block?`, `ledger?`, `failed?`, `agent?` | Palette list of the pane's recent commands. The choice is typed at the prompt without Enter. Opens no split, but runs the `rex-blocks` binary. Long text is shortened in the list, not when typed. `block` can be in any session. |

Run one from the CLI with `rex do blocks_open -s SESSION -b BLOCK`.

Sidecar flags: `rex-blocks --origin BLOCK --session SESSION [--ledger PATH] [--capture-format text|vt|html] [--wl-copy] [--rex PATH]`. `--list [--failed] [--agent] [--limit N]` prints blocks as tab-separated text and exits; control characters in the command and directory columns are escaped (`\n`, `\t`, `\u{1b}`) so each block is one row. `--list --json` prints one JSON object per line and leaves out commands that are unsafe to type (control characters, invisible or text-reordering characters such as U+202E, cut or redacted by the hook, or not UTF-8). `--failed`, `--agent`, `--json` and `--limit` are errors without `--list`. `--type-command=CMD` types CMD at the origin pane's prompt without Enter and exits. `REX_BLOCKS_ORIGIN`, `REX_SESSION`, `REX_BLOCKS_LEDGER` and `REX_BLOCKS_REX` are read as defaults.

### List without a split

```sh
cd ~/.config/rex/plugins/rex-blocks
rex-blocks --list --origin block:01-origin --session session:01 --ledger fixtures/ledger.jsonl
```

## Keys

| Key | List | Expanded block |
| --- | --- | --- |
| `j` `k` / arrows, `g` `G`, Home/End, PgUp/PgDn | move | scroll (`Space` also pages down) |
| `Enter` `l` / `Esc` `h` | expand | back |
| `Tab` | | switch ledger snippet / live capture |
| `/` | fuzzy filter (Enter keeps, Esc clears) | |
| `f` `a` `m` | toggle failed / agent / starred only | |
| `b` | star / unstar | same |
| `y` / `Y` | copy output / copy command | same |
| `r` | re-run in origin pane (asks `y` or Enter; any other key cancels) | same |
| `o` | focus origin pane, stay open | same |
| `q` | quit and focus origin pane | same |

`/`, `f`, `a` and `m` work in the list only. An expanded block and an open re-run prompt stay on their block when new commands arrive; the list follows the newest block while it is selected. `Ctrl+C` quits from anywhere; other Ctrl and Alt combinations do nothing. Pasted text goes into the search box, and is ignored elsewhere.

Stars are stored in `~/.local/share/rex-blocks/bookmarks.json`, shared by every open sidecar. A damaged file is reported and left as it is, not overwritten.

## Configuration

Options for `setup{}`:

| Option | Default | Meaning |
| --- | --- | --- |
| `binary` | `"rex-blocks"` | Sidecar executable. Use an absolute path; the split's shell may not share your `PATH`. |
| `ledger` | `$REX_LEDGER_DIR`, else `~/.local/share/rex-ledger` | Ledger directory (daily `commands/YYYY-MM-DD.jsonl`) or one JSONL file. `~` is allowed. |
| `renderer` | `"tui"` | `"tui"`, `"pixel"`, or `"auto"` (PixelGUI when its binary runs, else the TUI). |
| `bin` | `"rex-blocks-pixel"` | PixelGUI executable. |
| `placement` | `"auto"` | `"split"`, `"panel"` (floating), or `"auto"`: a panel for PixelGUI and a split for the TUI. |
| `panel_bounds` | `{ 0.12, 0.08, 0.76, 0.84 }` | Panel `{ x, y, w, h }` as fractions of the window. |
| `transparent` | `true` | Pass `--transparent` to PixelGUI. |
| `theme` | none | PixelGUI theme preset, such as `"auto"` or `"tokyo-night"`. |
| `direction`, `side`, `ratio` | `horizontal`, `after`, `0.5` | Split placement (`rex.session.new_split`): `horizontal` or `vertical`, `before` or `after`, and a number between 0 and 1. |
| `capture_format` | `text` | Format when copying a live capture: `text`, `vt`, `html`. `vt` and `html` copy the whole pane. |
| `wl_copy` | `false` | Also copy with `wl-copy` (same-host Wayland only). |
| `bind` | none | Key bound to `blocks_open`. |
| `pick_limit` | `500` | Most recent commands `blocks_pick` shows, up to Rex's prompt limit of 2000. It runs `rex-blocks --list --json`, so `binary` must be set. |

## How it works

The sidecar tails the ledger (inotify plus a 1 s polling fallback) and shows the entries for one origin pane. Output comes from the ledger snippet when there is one. Otherwise it slices a `rex capture` of the pane, which is a heuristic and is labelled as one. Copy uses OSC 52. Re-run types the command at the prompt, reads the line back, and presses Enter only if the line is exactly the empty prompt plus the command.

Details: [DESIGN.md](DESIGN.md), [LEDGER-SCHEMA.md](LEDGER-SCHEMA.md).
