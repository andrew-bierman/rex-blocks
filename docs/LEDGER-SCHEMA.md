# Ledger schema v1 (as read by rex-blocks)

rex-blocks reads a JSONL file: one JSON object per line, appended over time.
All parsing lives in `src/ledger.rs` (`parse_line`), so a format change touches
one file. Fixture: `fixtures/ledger.jsonl`.

## Status of the sibling ledger

`~/Code/rex-ledger` is being built concurrently. When this plugin was written,
`~/Code/rex-ledger/docs/DESIGN.md` and `~/.cache/rex-ledger-spike/findings.md`
**did not exist**. Only raw spike samples were present in
`~/.cache/rex-ledger-spike/` (`direct.jsonl`, `lua-ledger.jsonl`,
`recorder.lua`, `hook.bash`). This schema is therefore **defined here**, shaped
by those samples. When the sibling schema is final, reconcile in
`parse_line` and bump the version below.

Known mismatches / unknowns:

- The default path `$XDG_DATA_HOME/rex-ledger/ledger.jsonl` is a guess (the task
  says only "under `~/.local/share/rex-ledger/`"). Override with `--ledger` or
  `ledger =` in `setup{}`.
- The bash hook sample has **no output snippet and no human/agent flag**. Both
  are optional here; without a snippet, the expanded view falls back to a live
  capture.
- The hook's `cmd` comes from a DEBUG trap: junk entries occur (observed first
  entry: `PROMPT_COMMAND=__rl_precmd`) and compound commands are only partly
  captured. The adapter drops `PROMPT_COMMAND=*` and `__rl_*` commands.
- A Lua-recorder sample carried data as an OSC 7501 message (`x`, `cmd`, `cwd`,
  `dur`) rather than these field names. Not supported; the hook shape is.

## Fields

| Field | Type | Required | Meaning |
| --- | --- | --- | --- |
| `ts` | number | yes | Start time, epoch seconds (float). |
| `cmd` | string | yes | Command line as typed. Non-empty after trim, not junk. |
| `rex_block` | string | yes | Block id of the pane the command ran in. Blocks are matched against the sidecar's origin pane. |
| `id` | string | no | Stable entry id (bookmarks key on it). Default: `<rex_block>@<ts to 6 decimals>`. |
| `end` | number | no | End time, epoch seconds. Absent means still running (or unknown). Duration is `end - ts`. |
| `exit` | integer | no | Exit status. Absent means unknown or running. |
| `cwd` | string | no | Working directory when the command started. |
| `rex_session` | string | no | Session id. Not used for filtering today. |
| `host` | string | no | Host name. Display only (reserved). |
| `actor` | `"human"` / `"agent"` | no | Who ran it. Anything else reads as unknown. Drives the agent-only filter. |
| `snippet` | string | no | Output captured at command end (plain text; ANSI is stripped and control characters dropped on read). |
| `snippet_truncated` | boolean | no | The writer cut the snippet. Shown in the expanded view title. |

Unknown fields (`pid`, `ppid`, ...) are ignored.

## Reader rules

- Only bytes up to the last `\n` are parsed; a partial trailing line is buffered
  until completed. This is what makes reading a file being appended safe.
- Lines that fail to parse, miss a required field, or are junk are skipped, never
  fatal.
- Truncation (size shrinks below the read offset) or a new inode restarts from
  the beginning. Entries already shown are deduplicated by `id`.
- On first read of a file larger than 8 MiB only the last 8 MiB is read (the cut
  first line is dropped).
- Order is file order; the writer is expected to append chronologically.

## Versioning

There is no `v` field yet. Writers should only ever add optional fields to v1.
A breaking change gets a new schema version and an adapter branch in
`parse_line`.
