# Architecture

`rex-blocks` renders Warp-style command blocks for a single [Rex](https://www.superlogical.com/rex/docs/) terminal pane by pairing a minimal Lua plugin with either a Rust terminal sidecar (`rex-blocks`) or a local Bun + PixelGUI WebView host (`rex-blocks-pixel`). Both renderers read append-only JSONL command history produced by [rex-ledger](https://github.com/andrew-bierman/rex-ledger) rather than drawing into Rex's own pane surface.

## System Overview

```mermaid
flowchart LR
  subgraph RexServer["Rex Server (Lua Host)"]
    Init["init.lua / lua/rex_blocks.lua"]
    Resolve["target.resolve + rex.exec(--version)"]
    Layout["rex.session.new_split / new_layer"]
    Pick["rex.ui.pick (blocks_pick)"]
    Origin["Origin Shell Pane"]
  end

  subgraph Disk["Local Storage (XDG / REX_LEDGER_DIR)"]
    LedgerFiles["commands/YYYY-MM-DD.jsonl or *.jsonl"]
    Bookmarks["~/.local/share/rex-blocks/bookmarks.json"]
  end

  subgraph TUI["Rust TUI Sidecar (src/)"]
    Main["main.rs (event loop + signals)"]
    Tail["ledger.rs (Ledger / Tailer + notify)"]
    App["app.rs (pure state + Effect)"]
    UI["ui.rs (Ratatui virtualized draw)"]
    RexCLI["rex.rs (timeout-guarded rex CLI)"]
    Slice["slice.rs (prompt heuristic)"]
    Clip["clip.rs (OSC 52 + optional wl-copy)"]
  end

  subgraph Pixel["PixelGUI Host (packages/rex-blocks-pixel*)"]
    PCli["cli.ts (open / serve / setup)"]
    PServer["server.ts (127.0.0.1 HTTP + SSE)"]
    PLedger["ledger.ts (LedgerWatcher + snapshot)"]
    PApp["pixel-app.tsx (@zenbu-labs/pixel WebView)"]
    PWeb["rex-blocks-pixel-web (React UI)"]
  end

  Init --> Resolve
  Resolve --> Layout
  Resolve --> Pick
  Layout -->|renderer = tui| Main
  Layout -->|renderer = pixel / auto| PCli
  Pick -->|rex-blocks --list --json / --type-command| Main

  LedgerFiles --> Tail
  LedgerFiles --> PLedger
  Bookmarks <--> Main

  Tail --> Main --> App --> UI
  Main --> RexCLI --> Origin
  RexCLI --> Slice
  Main --> Clip

  PCli --> PServer
  PLedger --> PServer
  PServer -->|GET /api/blocks & SSE /api/events| PWeb
  PCli --> PApp --> PWeb
```

## Components and Module Boundaries

### 1. Rex / Amber Lua Plugin (`init.lua`, `lua/rex_blocks.lua`)

Rex plugins run inside the server's embedded Lua runtime where custom actions time out at 30 seconds and key-bound functions time out at 5 seconds. `lua/rex_blocks.lua` therefore performs only configuration validation, binary resolution, target resolution, and split/layer creation:

- **Entrypoint (`init.lua`)**: loads `lua.rex_blocks` beside the script. When invoked via `rex do` (`rex.args ~= nil`), it calls `M.setup{}` and returns nothing (returning a module table containing functions fails Rex's JSON script-return serializer). When required from `~/.config/rex/init.lua` or Amber (`main = "rex_blocks"`), it returns the module table.
- **Configuration validation (`M.validate_opts`)**: eagerly validates `renderer` (`"tui" | "pixel" | "auto"`), `placement` (`"auto" | "panel" | "split"`), `panel_bounds` (`{ x, y, w, h }` fractions within `[0, 1]`), `direction`, `side`, `ratio`, `capture_format`, `wl_copy`, `pick_limit` (`1..=2000`, matching `rex.ui.pick`'s server cap), `binary`, `bin`, `theme`, and `ledger` at config load time rather than deferring errors until split creation.
- **Minimal-`PATH` binary resolution (`M.resolve_binary`)**: resolves bare names such as `rex-blocks` and `rex-blocks-pixel` under minimal `launchd`/`systemd` environments (`/usr/bin:/bin`). Searches `PATH`, Amber's `plugin.prefix` / `AMBER_PREFIX`, `$XDG_DATA_HOME/rex/plugins/.amber/bin`, `~/.local/share/rex/plugins/.amber/bin`, `~/.local/bin`, `~/.bun/bin`, `~/.cargo/bin`, `/opt/homebrew/bin`, and `/usr/local/bin`.
- **Origin targeting (`M.resolve_origin`)**: rejects empty `block=""` values (which Rex would silently resolve to the focused pane) and calls `rex.call("target.resolve", ...)` scoped by full `block:` ID or `ctx.session_id` to obtain the canonical `(block_id, session_id, window_id)` tuple.
- **Registered actions**:
  - `blocks_open`: verifies the target pane belongs to `ctx.session_id`, probes the selected binary with `rex.exec({ bin, "--version" }, { timeout = 3 })`, selects `"panel"` (`rex.session.new_layer`) or `"split"` (`rex.session.new_split`) via `M.resolve_placement`, and spawns a `com.superlogical.terminal.shell` block executing `M.argv` or `M.pixel_argv`.
  - `blocks_pick`: palette-only fallback with no split. Runs `rex-blocks --list --json --limit <pick_limit>`, constructs `rex.ui.pick` items in `M.pick_items` (capped at `PICK_TEXT = 300` bytes per field and `PICK_BYTES = 480 KiB` total JSON payload to stay below Rex's 512 KiB prompt limit), and delegates typing to `rex-blocks --type-command=<CMD>`.

### 2. Rust TUI Sidecar (`src/`)

The sidecar is structured around an Elm-style pure state core (`src/app.rs`) driven by an imperative shell (`src/main.rs`):

| Module | Responsibility | Key Types / Functions |
| --- | --- | --- |
| `src/main.rs` | CLI parsing (`clap`), `--list` / `--type-command` one-shot modes, Unix signal handling (`SIGTERM`, `SIGINT`, `SIGHUP`), `notify` + 1 s fallback poll loop, `Effect` execution. | `Args`, `for_origin`, `select`, `write_list`, `run`, `apply` |
| `src/ledger.rs` | Sole owner of the ledger wire format (`v: 1` hook shape and legacy shape), offset-tracking `Tailer`, multi-file `Ledger`, snippet sanitization, and invisible/bidi character classification. | `Entry`, `Actor`, `Parsed`, `Stats`, `Tailer`, `Ledger`, `parse_line_ex`, `settle`, `is_unsafe_char` |
| `src/app.rs` | Pure state machine (zero terminal or `rex` I/O), fuzzy matching (`nucleo-matcher`), selection persistence across filter/eviction transitions, and confirmation pinning. | `App`, `Mode`, `Source`, `Effect`, `Filters`, `Live`, `MAX_ENTRIES` |
| `src/ui.rs` | Stateless Ratatui renderer with responsive header/footer degradation, virtualized list windowing, grapheme-accurate hard wrapping (`unicode-segmentation`), and middle-elided confirmation prompts. | `draw`, `list`, `detail`, `detail_window`, `wrap_rows`, `confirm_rows` |
| `src/rex.rs` | Timeout-guarded `rex` CLI wrapper (`RUN_TIMEOUT = 10s`, `focus_on_quit = 1s`), minimal-`PATH` `resolve_rex_bin`, foreground shell verification, and clear-type-readback staging. | `Rex`, `PaneState`, `resolve_rex_bin`, `pane_state_from`, `looks_like_empty_prompt`, `typed_matches` |
| `src/slice.rs` | Prompt-symbol heuristic slicer extracting a command's output from whole-pane `rex capture --format text` scrollback, including two-line prompt stripping and repeated-run detection. | `Slice`, `prompt_symbol`, `slice_after_command` |
| `src/clip.rs` | Base64 OSC 52 emitter (`ESC ] 52 ; c ; <b64> ESC \`, capped at `MAX_BYTES = 100_000`) plus optional timeout-guarded `wl-copy` (`WL_COPY_TIMEOUT = 3s`). | `osc52`, `copy`, `wl_copy_with` |
| `src/bookmarks.rs` | Multi-sidecar-safe JSON bookmark persistence with advisory file locking (`bookmarks.lock`), symlink preservation, atomic PID-scoped temp rename, and refuse-to-overwrite protection on corrupt files. | `default_path`, `load`, `save`, `toggle` |

### 3. PixelGUI Host and Web Frontend (`packages/rex-blocks-pixel`, `packages/rex-blocks-pixel-web`)

When `renderer = "pixel"` (or `"auto"` with `rex-blocks-pixel` available), `blocks_open` launches a Bun-compiled standalone CLI (`packages/rex-blocks-pixel/src/cli.ts`) paired with an embedded React web bundle (`packages/rex-blocks-pixel-web`):

- **CLI (`packages/rex-blocks-pixel/src/cli.ts`)**: supports `open`, `serve`, and `setup`. Starts the loopback HTTP/SSE server, passes the tokenized URL via `REX_BLOCKS_URL` environment variable (never argv, avoiding local `ps` exposure), and spawns the `@zenbu-labs/pixel` host (`dist/bin.js` via Bun/Node or the Electron runtime binary directly) with `dist/pixel-app.js`.
- **Loopback Server (`packages/rex-blocks-pixel/src/server.ts`)**: binds strictly to `127.0.0.1` on an ephemeral port (`port = 0` by default) with a 256-bit random bearer token (`crypto.randomBytes(32)`). Serves static assets from `assets.ts` / `assets.generated.ts`, `GET /api/blocks` (JSON snapshot), and `GET /api/events` (SSE stream with 15 s `: keepalive` heartbeats, SHA-1 snapshot deduplication via `snapshotSignature`, and backpressure-aware `desiredSize` flushing).
- **Ledger Reader (`packages/rex-blocks-pixel/src/ledger.ts`)**: mirrors `src/ledger.rs` parsing rules (`MAX_LINE_BYTES = 256 KiB`, `MAX_SNIPPET_BYTES = 16 KiB`, `MAX_TOTAL_BYTES = 8 MiB`, `MAX_DAY_FILES = 3`, `MAX_ENTRIES = 20_000`, matching `INVISIBLE` regex and `{"` fragment recovery). Combines `fs.watch` (25 ms debounce, inode/rename staleness tracking) with a 500 ms polling loop guarded by `ledgerFingerprint` (stat `ino`, `size`, `mtimeMs`, `ctimeMs`) so unchanged files are not re-parsed.
- **Pixel WebView (`packages/rex-blocks-pixel/src/pixel-app.tsx`, `pixel-config.ts`)**: maps Rex terminal palette colors into a base64url `terminalTheme` query payload, mounts `<WebView>` with `onOpenWindow="deny"`, and binds `Ctrl+Q` to terminate cleanly.
- **Web UI (`packages/rex-blocks-pixel-web/src/`)**: React 19 UI (`BlocksApp.tsx`, `BlockCard.tsx`, `blocks-state.ts`, `lib/theme.ts`) consuming `/api/blocks` and `/api/events`, supporting live filtering, inspection, and clipboard copy.

## Data Flow and Lifecycle

### Ledger Ingestion and Tailing

1. **Discovery**: `Ledger::files` checks whether `--ledger` names a single `.jsonl` file or a directory. In directory mode it prefers `<root>/commands/*.jsonl` (the `rex-ledger` layout) and falls back to `<root>/*.jsonl`, sorted lexicographically by date (`YYYY-MM-DD.jsonl`).
2. **Bounded initial load**: On first poll, `Ledger::poll` loads at most `INITIAL_FILES = 3` newest day files within a shared `INITIAL_CAP = 8 MiB` byte budget (newest first). If a file exceeds the remaining budget, `Tailer::poll` seeks to `len - cap - 1` and discards bytes up to the first newline (`skipping = true`), flagging `older_not_loaded = true`.
3. **Incremental tailing**: `Tailer` reads in `CHUNK = 1 MiB` increments, tracks file offset, Unix inode (`ino`), and a 64-byte `ANCHOR` immediately preceding the offset. Partial lines without `\n` stay buffered in `partial` up to `MAX_LINE = 256 KiB`.
4. **Wakeups**: `src/main.rs` attaches a `notify::RecommendedWatcher` configured with `EventKindMask::CORE` (filtering out read-open events that would self-trigger) plus a 1 s polling fallback. Single-file ledgers watch their parent directory `NonRecursive`; ledger directories watch `Recursive`.
5. **Session/origin scoping & settlement**: `for_origin` retains entries where `entry.block == origin` and `entry.session` is either absent (legacy rows) or equal to `--session`. `App::push` deduplicates by `entry.id` (later row replaces earlier row), sorts by `ts` (handling out-of-order completion timestamps from nested shells or midnight rollovers), and evicts oldest entries past `MAX_ENTRIES = 20_000`.

### Rendering and Event Loop (`src/main.rs`, `src/ui.rs`)

- Terminal raw mode + bracketed paste (`EnableBracketedPaste`) are enabled on startup; a custom panic hook and Unix signal handlers (`SIGTERM`, `SIGINT`, `SIGHUP`) guarantee terminal restoration (`ratatui::try_restore`).
- `event::poll(Duration::from_millis(250))` bounds UI wakeup latency while checking `stop` and `notify` notifications on every iteration.
- `ui::list` virtualizes `ListItem` construction to at most `area.height / 2 + 1` rows around `list_offset` and `selected`, avoiding O(N) widget construction over 20,000 entries per keypress.
- `ui::detail_window` caches grapheme-wrapped line ranges (`Wrapped { width, rows }`) on `Live` captures (up to ~100k lines) so scrolling is O(viewport height) until pane width changes.

### Re-run and Live Capture IPC (`src/rex.rs`, `src/slice.rs`)

`rex-blocks` never speaks the undocumented Rex control socket directly; it invokes the `rex` CLI in its own Unix process group with piped stdout/stderr drained by dedicated reader threads and enforced by `RUN_TIMEOUT = 10s`:

1. **Pre-confirmation gates (`App::ask_rerun`)**: refuses truncated (`cmd_truncated`), secret-redacted (`[REDACTED]`), invalid-UTF-8 (`\u{FFFD}`), or unsafe-character (`is_unsafe_char`) commands, and pins `(cmd, cwd)` in `pending_rerun` so incoming ledger rows cannot swap the target before the user presses `y`/`Enter`.
2. **Idle shell check (`Rex::pane_state`)**: runs `rex block call -s SESSION -b BLOCK process` and verifies `child.pid == foreground.pid` and `foreground.name` matches an allowlisted shell (`is_shell`), rejecting active subcommands and non-shell roots (e.g., `exec python3`).
3. **Clear-and-readback staging (`Rex::stage`)**: writes `Ctrl+E Ctrl+U` (`\x05\x15`), waits `SETTLE = 200ms`, captures the last non-empty screen line (`rex capture --format text --trim`), verifies `looks_like_empty_prompt` (rejecting continuation prompts like `dquote>` and `read` prompts), writes `cmd`, waits `200ms`, and confirms `typed_matches(&blank, &typed, cmd)`. Only on an exact match does `Rex::rerun` send `\r`; any mismatch clears the line again and returns an error.

## Storage Layout

| Path | Owner | Purpose |
| --- | --- | --- |
| `$REX_LEDGER_DIR/commands/YYYY-MM-DD.jsonl` or `${XDG_DATA_HOME:-~/.local/share}/rex-ledger/commands/YYYY-MM-DD.jsonl` | Read-only consumer (written by `rex-ledger`) | Daily JSONL command logs (`v: 1` or legacy schema). |
| `${XDG_DATA_HOME:-~/.local/share}/rex-blocks/bookmarks.json` | `src/bookmarks.rs` | Pretty-printed JSON array of bookmarked entry IDs shared across sidecars. |
| `${XDG_DATA_HOME:-~/.local/share}/rex-blocks/bookmarks.lock` | `src/bookmarks.rs` | Advisory lockfile serializing read-modify-write bookmark toggles. |
| `${XDG_DATA_HOME:-~/.local/share}/rex-pixel/` | `packages/rex-blocks-pixel/src/cli.ts` | Bootstrapped `@zenbu-labs/pixel` Electron runtime installed by `rex-blocks-pixel setup`. |
| `${XDG_STATE_HOME:-~/.local/state}/pixel/logs/rex-blocks-pixel.stderr.log` | `packages/rex-blocks-pixel/src/cli.ts` | Direct Electron launch stderr log (when not launched via `dist/bin.js`). |

## Failure Modes and Recovery

- **Corrupt or interleaved JSONL writes**: `Tailer::parse_bytes` recovers valid entries appended after an unterminated crash fragment by scanning for embedded `{"` boundaries while incrementing `Stats::bad`. Unknown `v` / `kind` increment `Stats::unsupported`; lines above `256 KiB` increment `Stats::oversize`. Counts surface in the TUI header (`N lines skipped`) and PixelGUI snapshot so schema drift is never silent.
- **In-place ledger rewrites or rotation**: `Tailer::poll` detects inode change, file shrinkage (`len < offset`), or mutation of the 64-byte pre-offset `anchor` and resets to offset 0; `App::push` deduplicates re-emitted IDs.
- **Partial directory read failures**: `Ledger::poll` tolerates individual unreadable day files, reporting `unreadable` count in the header and failing only if *every* tailed file fails.
- **Stalled `rex` server or `wl-copy` daemon**: `Rex::run_within` kills the entire child process group (`SIGKILL`) at `10s` (`1s` on quit focus); `clip::wl_copy_with` kills hung `wl-copy` processes at `3s` while preventing zombies.
- **Damaged `bookmarks.json`**: `bookmarks::load` starts cleanly with an empty set on startup, while `bookmarks::toggle` refuses to overwrite an unreadable or syntactically invalid file so user bookmarks are never silently wiped.
- **Stalled SSE clients (`server.ts`)**: `flush()` checks `controller.desiredSize <= 0` and skips intermediate snapshots rather than buffering unbounded payloads, flushing only the latest `currentSnapshot` when the client drains (`pull()`).
- **Custom Rex server sockets**: because Rex panes do not export a server address, users running a non-default `--listen` socket point `REX_BLOCKS_REX` to a wrapper ending with `exec rex -S <endpoint> "$@"`.
