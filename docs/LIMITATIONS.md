# Limitations and untested

## Tested

- Unit tests (`mise run test`), including a 50k-entry load, day rollover and fixtures of real hook output.
- `mise run smoke` (`scripts/smoke.sh`), which runs against a live Rex server in a throwaway session labelled `polish-rex-blocks`. It is not part of `mise run test`. CI runs it through `scripts/e2e`, inside the disposable server that `tests/e2e_rex.py` starts. It covers open via the Lua action, list, live tail, live capture, filters, stars, re-run, re-run with half-typed input, busy refusal, jump and quit.
- `tests/tui_pty_e2e.py` (part of `scripts/e2e`) drives the real TUI in a pseudo-terminal with a stand-in `rex`: terminal restore on quit and signals, a stalled `rex`, damaged, symlinked and concurrently written stars, copying live output, late ledger rows and unreadable files. `tests/cli.rs` does the same for the command line.
- `rex config check` (`mise run lua-check`), and `mise run lua-test` (`rex do tests/lua_unit.lua`), which runs the real binary over the fixtures.

## Untested

- `blocks_pick`'s `rex.ui.pick` prompt, its failure logging and its `write` typing. `rex do` would pop a prompt on a live Rex app. Only its item builder and argv were run, over the real binary's `--list --json` output.
- Whether a real Rex client writes OSC 52 to the system clipboard. The server emits a `clipboard_written` event, but no client was attached to confirm. A Mac client attached over Tailscale may behave differently from a local one.
- The `wl-copy` fallback. Testing it would overwrite the real clipboard, and it only reaches the server host's clipboard.
- That `rex focus` visibly moves focus in a client. The calls succeed, but the tests were headless.
- Alignment with rex-ledger's final design. Only its hook exists as a reference, and the adapter reads the hook's real output.
- zsh. The hook was exercised in interactive bash only.
- Re-run's read-back check relies on the screen showing the typed line. It was tested with one prompt (two lines, right-aligned symbol) in one shell.
- Live macOS and Windows integration. The Mac arm64 build, unit tests, and Rex config check passed.

## Known limits

- The rex-ledger hook records no output snippet, so blocks show no output preview. Enter opens a live capture instead. Its `actor` is `human` unless an agent env var is set, which is an assumption, not a measurement.
- Live capture cannot isolate one command. A line counts as the command's only when it ends with the command after a prompt symbol (`$`, `%`, `>`, `❯`). Otherwise the view says the command was not found. Repeated commands are labelled and the last one is shown. It is wrong for multi-line commands and for prompts whose symbol is a plain word. It is unavailable in the alternate screen (`less`, editors) or after the pane closes. Scrollback is about 64 MiB (about 100k lines).
- Rex gives panes no server address. On a server with a custom `--listen` socket, the sidecar's `rex` calls go to the default server unless `REX_BLOCKS_REX` names a wrapper that passes `-S`. End the wrapper with `exec rex -S ... "$@"`.
- One pane's blocks per sidecar. There is no cross-pane view.
- Re-run uses the pane's current directory, not the recorded `cwd`. The confirm prompt says so. Vi mode, wrapped or very long commands, right-side prompts, control characters, newlines, invisible or text-reordering characters (zero-width spaces, bidirectional overrides), commands the ledger marks truncated and commands with a `[REDACTED]` secret are refused. So is a line that does not end in a prompt symbol (`$`, `%`, `#`, `>` or a non-ASCII symbol such as `❯`), because the shell may be waiting in `read`. A `read` prompt that itself ends in one of those symbols is not detected. A pane whose root process is not a known shell (after `exec python3`, say) counts as busy.
- Reading the line back and pressing Enter are two separate `rex` calls. Text typed into the origin pane between them is run with the command.
- Ledger entries cleared by truncation stay on screen until the sidecar restarts.
- A crashed writer's unterminated fragment is counted as lost and never timed out. A rewrite that leaves the 64 bytes before the read offset identical is not detected.
- Lines that cannot be read are counted in the header. Entries are capped at 20,000, and the header says when older history was not loaded.
