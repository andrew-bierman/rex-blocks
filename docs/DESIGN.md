# rex-blocks design

## Why a sidecar

Rex draws its own panes. Plugins cannot draw into them, and the block-plugin
protocol is undocumented (not built on). Rex Lua has only `rex.ui.input` and
`rex.ui.pick` (palette prompts), no panels, status or toasts. A Warp-style block
view therefore has to be its own terminal program, placed in a split beside the
pane it describes. The Lua side stays tiny: it registers actions and opens that
split (`rex.session.new_split` with a `rex.layout.block` command), passing the
origin block id in argv.

`blocks_pick` is the no-sidecar fallback: a `rex.ui.pick` list over the same
ledger, typing the chosen command at the prompt.

## Architecture

```
ledger dir/file --(Ledger/Tailer: notify + 1s poll)--> adapter (ledger.rs) --> App (app.rs, pure)
                                                                      |  Effects
rex CLI <--(rex.rs: capture, focus, block call)------ main.rs -------+--> clip.rs (OSC 52)
                                           ui.rs (ratatui) <-- App state
```

- `ledger.rs`: line parsing (legacy and hook shapes), `Tailer` (one file) and `Ledger` (a directory of day files). The only file that knows the format.
- `app.rs`: state and keys; returns `Effect`s so it is unit-testable without a
  terminal or Rex.
- `rex.rs`: shells out to the `rex` CLI (no hand-rolled socket protocol).
- `slice.rs`, `clip.rs`, `bookmarks.rs`, `ui.rs`: one job each.

## Spike findings (Rex 0.1.0-preview.22, API revision 19)

1. **Ledger fields.** Originally `findings.md` and `~/Code/rex-ledger/docs/DESIGN.md`
   did not exist and the schema was defined here from raw spike samples. That claim
   is stale: `~/Code/rex-ledger/hooks/ledger.sh` now writes `v:1` lines with ms
   timestamps, `dur_ms`, `block`/`session` and daily files under `commands/`, and the
   adapter reads that shape (and the legacy one). `rex-ledger/docs/DESIGN.md` and
   `findings.md` are still absent, so alignment is to the hook, not to a design doc.
   See [LEDGER-SCHEMA.md](LEDGER-SCHEMA.md). The hook's `cmd` can be junk
   (`PROMPT_COMMAND=__rl_precmd`), filtered in the adapter.
2. **Tailing.** An offset-based reader that parses only up to the last newline and
   buffers the tail read 3000/3000 lines intact against a concurrent `O_APPEND`
   writer (lines to 70 KB, some written in two `write()` calls). inotify is
   available. This is covered by a unit test in the crate too.
3. **Full output.** `rex capture` returns whole-pane scrollback (~100k lines;
   300k-line command captured ~96k lines in ~0.17 s) with **no per-command
   boundaries**, and only the visible 24 lines under alternate screen. So the
   ledger snippet is primary, and scrollback is best-effort via prompt matching
   (`slice.rs`), labelled heuristic. `block.method format` with `max_bytes` plus
   `blob_read` could read a cheap tail; not needed yet because `rex capture` is fast
   enough and simpler.
4. **Clipboard.** OSC 52 from a sidecar makes the server emit `clipboard_written`
   (observed again in the smoke test). Whether a client turns that into a system
   clipboard write is client-dependent and UNTESTED; a Mac client may be attached
   over Tailscale, so `wl-copy` on the server would not reach it. OSC 52 is primary,
   `wl-copy` is an opt-in same-host extra.
5. **Origin mapping and focus.** The split's `REX_BLOCK` is the sidecar's own block,
   not the origin, so `blocks_open` passes `ctx.block_id` (or `block=`) in argv.
   `rex focus -s SESSION BLOCK` returns focus (positional, no `-b`; needs `-s`).
   `rex send` / block method `write` type into the origin; `process` tells whether
   the shell is idle.

What was **denied** by the spike, and how the design copes: capture cannot isolate a
command (so snippet-first); the sidecar cannot know its origin from env (argv);
the ledger has no snippet or actor (optional fields, honest empty states);
scrollback is not available for TUIs/alternate screen (labelled unavailable).

## Decisions

- **Rust + ratatui + crossterm**, matching `~/Code/rex-rune/tui`. No concrete reason
  for Go.
- **One origin pane per sidecar.** Matches "navigable view over a pane's ledger data";
  no cross-pane view until asked for.
- **Re-run is typed, not executed behind the pane's back**: confirm, check `process`
  (shell is foreground), refuse control characters. It runs in the pane's current
  directory.
- **Snippet beats capture.** A snippet is recorded at command end; a capture is
  whatever is still in scrollback now.
- **Actions follow the documented rules**: names `blocks_open` / `blocks_pick`
  (lowercase, digits, underscores, no dots), `args` schemas declared, only `ctx.block_id`
  and `ctx.session_id` used, both run well under the 30 s action limit (and the 5 s
  key-bound limit; `new_split` is a single call).
- **`bookmarks.json` in `~/.local/share/rex-blocks/`**, keyed by entry id.

## Prior art and libraries

Preferred maintained crates over hand-rolled code (versions checked on crates.io on
2026-11-24):

| Need | Choice | Why / alternatives |
| --- | --- | --- |
| TUI | `ratatui` 0.30 + `crossterm` 0.29 | Same as rex-rune/tui. |
| CLI args | `clap` 4 (derive, env) | Standard. |
| JSON | `serde`, `serde_json` | Standard. |
| File watching | `notify` 9 | Maintained, inotify backend. Polling fallback is hand-written (a few lines) because the file may be missing or the watch may fail, and appends must be re-read by offset regardless. |
| Fuzzy filter | `nucleo-matcher` 0.3 | Helix's matcher, current. `fuzzy-matcher` last released 2020. |
| XDG paths | `directories` 6 | Data dir and default ledger path. |
| ANSI stripping | `strip-ansi-escapes` 0.2 | vte-based; applied to snippets. |
| Errors | `anyhow` | Standard. |
| OSC 52 | `base64` 0.22 + one `write!` | Hand-rolled on purpose: the only OSC 52 crate found (`osc52` 0.1.0) has ~11 recent downloads. `arboard` / `copypasta` talk to the *local* display server, which is wrong when the Rex client is on another machine; they are heavy dependencies for an unreliable path. Same escape as rex-rune/tui. |
| Multi-line editing | `tui-textarea` not used | Nothing in blocks needs multi-line input; the only input is a one-line filter. Adding it would be speculative. |
| Temp files in tests | `tempfile` (dev) | Honors `TMPDIR` (set to `~/.cache`, never `/tmp`). |

Hand-rolled parts, justified: the tail reader (`Tailer`: offset, partial-line
buffer, inode/truncation reset; needs exact semantics and is unit-tested), the prompt
slicer (no library can know this user's prompt), the `rex` CLI wrapper (the control
API has no Rust SDK in the docs; shelling out matches how rex-rune/tui and the spike
worked).

Rex-side prior art: `~/Code/rex-rune/tui` (MIT, "Copyright (c) 2026 shuv") was read
for conventions (crate set, OSC 52 form, edition 2024, mise task layout). Nothing was
copied. `~/Code/rex-rune-community` is a rex-tui fork, not a Lua plugin collection; no
other Rex Lua plugin conventions were found, so the Lua layout follows the Rex docs:
a module under `lua/`, loaded with `require` ([Configuration File](https://www.superlogical.com/rex/docs/customize/config.md)).
Warp's blocks were the product reference only.

## Lua notes found while testing

- In `rex do` scripts `require` resolves beside the script, so `init.lua` requires
  `lua.rex_blocks`; configs use `package.path` and `rex_blocks`.
- A script's return value is encoded as JSON, so `init.lua` returns nothing in script
  mode (returning the module raised "cannot encode Lua function as JSON").
- `rex.args` is only set in scripts; `init.lua` uses it to auto-register for tests.

## Roadmap (not built)

1. Reconcile with rex-ledger's final `docs/DESIGN.md` once it exists (snippet, actor,
   `trunc` entries should not be re-runnable).
2. Confirm clipboard behaviour per client (local Linux, Mac over Tailscale); add a
   `clipboard_written` round trip check.
3. Better output boundaries if Rex ever exposes OSC 133 marks or per-command ranges.
4. Multi-pane / session-wide view with jump-to-block.
5. Verify `blocks_pick` on a connected app and add an Enter-to-run variant.
