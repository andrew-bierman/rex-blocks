# Ledger schema (as read by rex-blocks)

All parsing lives in `src/ledger.rs` (`parse_line_ex`), so a format change touches
one file. rex-blocks reads **two shapes** of one JSONL line, told apart by the `v`
field. Fixtures: `fixtures/ledger.jsonl` (legacy shape) and
`fixtures/hook-ledger/commands/*.jsonl` (real output of the rex-ledger hook).

## Status of the sibling ledger

rex-ledger's `hooks/ledger.sh` now exists and writes the shape in
"Hook shape" below. The fixtures in `fixtures/hook-ledger/` are lines produced by
that script (run in an interactive bash with `REX_LEDGER_DIR` pointing at a cache
directory), not hand-written.

Still **not** aligned, honestly:

- The hook header says the format "is described in docs/DESIGN.md". At the time of
  writing rex-ledger's `docs/` was empty and its findings file
  does not exist. The schema below is derived from the hook source and its output,
  not from a design doc. **Re-check against rex-ledger's final DESIGN.md before
  calling it aligned.**
- The hook records no output snippet. `snippet` stays optional here; without it the
  expanded view falls back to a live capture.
- The hook's `actor` is `human` by assumption when nothing marks an agent
  (`actor_src: "default"`), because a write into the pane by `rex send` looks like
  typing. rex-blocks shows what the ledger says and does not look at `actor_src`.
- A hook line written outside a Rex pane has `"block": null`; it is counted as skipped
  (no pane to attach it to).

## Layout on disk

rex-blocks takes a path, `--ledger` / `ledger =` in `setup{}`:

- a **directory** (default): the hook's layout, `<dir>/commands/YYYY-MM-DD.jsonl`, or
  `*.jsonl` directly in `<dir>` when there is no `commands/`. Day files sort by name.
  The default directory is `$REX_LEDGER_DIR` (as the hook reads it), else
  `$XDG_DATA_HOME/rex-ledger` (`~/.local/share/rex-ledger`).
- a **single file** (path ends in `.jsonl` or is a file): tailed as is.

In directory mode the reader loads at most the last 3 day files (and at most 8 MiB in
total, newest first) and keeps tailing them, adding a newer file as soon as one appears. The hook names a
file by each shell's local date, so rows can still arrive in a file that is not the newest.
Older day files present at startup
are not read unless they change; then only the appended rows are read (the whole file again if it
was truncated, replaced or rewritten). Day rollover loses nothing (tested). A file that cannot be read does not hide the others; the
header counts it. When older files or the
head of a large file were left out, the header shows `(older history not loaded)`.

## Fields

| Field | Type | Required | Meaning |
| --- | --- | --- | --- |
| `v` | integer | no | Absent: legacy shape. `1`: hook shape. Any other value: the line is **unsupported** (skipped and counted, never guessed at). |
| `kind` | string | no | Absent or `"command"`. Any other kind is unsupported (skipped and counted). |
| `ts` | number | yes | Start time. Epoch **seconds** (float) or epoch **milliseconds** (integer). Values >= 1e11 are read as milliseconds. |
| `cmd` | string | yes | Command line. Non-empty after trim and not junk (`PROMPT_COMMAND=*`, `__rl_*`). |
| `rex_block` or `block` | string | yes | Block id of the pane. Either name is accepted; `rex_block` wins. |
| `id` | string | no | Stable entry id (bookmarks key on it). Default: `<block>@<ts seconds to 6 decimals>`. |
| `end` | number | no | End time, same unit as `ts`. Ignored when earlier than `ts`. |
| `dur_ms` | number | no | Duration in ms, used when `end` is absent: `end = ts + dur_ms / 1000`. |
| `exit` | integer | no | Exit status. |
| `cwd`, `host` | string | no | Display only. |
| `rex_session` or `session` | string | no | Session id. Block ids are session-scoped, so entries naming a different session than the sidecar's are dropped; entries without one are kept. |
| `actor` | `"human"` / `"agent"` | no | Anything else reads as unknown. Drives the agent-only filter. |
| `snippet` | string | no | Output at command end. ANSI is stripped, control characters dropped, capped at 16 KiB (`snippet_truncated` is then set). |
| `snippet_truncated` | boolean | no | The writer (or the reader's cap) cut the snippet. |

**Optional fields are lenient**: a field of the wrong type (`"exit":"oops"`, `"cwd":7`)
is ignored; it never drops the entry. A wrong-typed *required* field makes the line
bad. Unknown fields (`user`, `shell`, `pid`, `tty`, `actor_src`, ...) are ignored.

### Hook shape (`v: 1`, from `rex-ledger/hooks/ledger.sh`)

```json
{"v":1,"kind":"command","id":"host.3937320.1795499556428","ts":1795499556428,"dur_ms":1,"exit":0,"cmd":"echo hello","trunc":false,"cwd":"/w","host":"host","user":"u","shell":"bash","pid":3937320,"tty":null,"session":"session:01","block":"block:01-origin","actor":"agent","actor_src":"env:REX_LEDGER_ACTOR"}
```

`ts` is integer ms, `dur_ms` replaces `end`, ids are `host.pid.start_ms`, and the pane
is `block` / `session`. `trunc: true` means the hook cut `cmd` at 2000 bytes. Both
readers keep the flag: the TUI refuses to re-run such an entry, `--list --json` leaves
it out, and the pixel panel labels its copy button.

### Legacy shape (no `v`)

The original rex-blocks v1: `ts` in float seconds, `end`, `rex_block`, `rex_session`,
optional `snippet`. Kept for older data and as a convenient fixture format.

## Reader rules

- Only bytes up to the last `\n` are parsed; a partial trailing line is buffered until
  completed. Lines over 256 KiB are dropped without being buffered (the buffer never
  grows past that) and counted.
- Bytes that are not UTF-8 are shown as `\uFFFD`. A command with any is listed but, like a
  truncated one, never re-run or offered by `--list --json`.
- Every dropped line is counted: **bad** (not JSON, missing or mistyped required
  field), **unsupported** (unknown `v`/`kind`), **oversize**. The header shows
  `N lines skipped`, and the empty-list message says so, so schema drift does not look
  like an empty ledger. Junk commands are hidden silently on purpose.
- A line that is garbage only because a crashed writer left an unterminated fragment in
  front of it (`{"ts":1,"cmd":"cra{"v":1,...}`) is recovered from the first embedded `{"`
  that parses; the fragment itself is counted as lost. A fragment is never given up on
  by timeout (not implemented).
- Truncation, a new inode, **or an in-place rewrite** (the 64 bytes before the read
  offset no longer match what was read) restart from the beginning. Re-read entries are
  deduplicated by `id`. A rewrite that keeps those 64 bytes identical is not detected.
- On first read, only the newest 8 MiB (and 3 day files) are loaded. The app keeps at most
  20,000 entries in memory, dropping the oldest (`(older history not loaded)`).
- Order is by start time (`ts`), not file order: the hook writes a row when its command ends,
  so a nested `bash` is written after everything run inside it.
- A later row with the same `id` replaces the earlier one, so a writer may append a row without
  `end` when a command starts and the complete row when it ends.

## Versioning

An unknown `v` is skipped and counted, never read as v1. Writers should only add
optional fields to a version. A breaking change gets a new `v` and a branch in
`parse_line_ex`.
