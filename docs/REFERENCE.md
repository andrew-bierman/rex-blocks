# Reference

## Actions and flags

Actions (registered by the Lua side):

| Action | Args | Does |
| --- | --- | --- |
| `blocks_open` | `block?`, `binary?`, `ledger?`, `focus?` | Splits next to the pane and starts the sidecar for that pane. `block` overrides the current pane. |
| `blocks_pick` | `block?`, `ledger?`, `failed?`, `agent?` | Palette list of the pane's recent commands. The choice is typed at the prompt without Enter. Needs no sidecar. |

Run one from the CLI with `rex do blocks_open -s SESSION -b BLOCK`.

Sidecar flags: `rex-blocks --origin BLOCK --session SESSION [--ledger PATH] [--capture-format text|vt|html] [--wl-copy] [--rex PATH]`. `--list [--failed] [--agent]` prints blocks as tab-separated text and exits. `REX_BLOCKS_ORIGIN`, `REX_SESSION`, `REX_BLOCKS_LEDGER` and `REX_BLOCKS_REX` are read as defaults.

### List without a split

```sh
cd ~/.config/rex/plugins/rex-blocks
rex-blocks --list --origin block:01-origin --session session:01 --ledger fixtures/ledger.jsonl
```

## Keys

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

Details: [DESIGN.md](DESIGN.md), [LEDGER-SCHEMA.md](LEDGER-SCHEMA.md).
