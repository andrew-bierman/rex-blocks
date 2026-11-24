---
title: Rex Blocks safety guards need an independent invariant and a single write path
date: 2026-11-24
category: workflow-issues
module: rex-blocks
problem_type: workflow_issue
component: tooling
severity: high
applies_when:
  - "Adding or changing anything that types into a Rex pane (re-run, blocks_pick, new pickers)"
  - "Filtering ledger entries for display or action"
  - "Reviewing a safety check that compares state before and after a mutation"
tags: [rex-blocks, read-back, confirm-step, ledger, session-filter, lua]
---

# Rex Blocks safety guards need an independent invariant and a single write path

## Context

A review pass found three defects of one shape: a safety guard existed but
could be satisfied by the very state it was meant to catch, or a second code
path skipped the guard entirely.

## Guidance

1. **Anchor read-back checks to an invariant, not to a baseline taken after the
   mutation.** Re-run cleared the line (ctrl+e, ctrl+u), read the result as
   `blank`, typed the command, and checked `typed == blank + cmd`. If the clear
   failed (vi-mode, PS2 continuation inside a quote or heredoc, non-readline
   shell) the leftover text became part of `blank` and the check passed. The
   fix is `looks_like_empty_prompt` in `src/rex.rs`, which requires the last
   word to be a prompt symbol and rejects continuation prompts (`>`, `dquote>`,
   `heredoc>`). Test: the `looks_like_empty_prompt` cases beside it. Not done:
   matching the prompt token against the previous prompt (optional hardening).
2. **Session is part of the identity of a block id.** Ids like `block:01`
   repeat across sessions, and the ledger is shared. Filter on block id and
   session (entries without a session are kept). Test:
   `same_block_id_in_another_session_is_dropped` in `src/main.rs`; see
   `docs/LEDGER-SCHEMA.md`. Host filtering is deliberately not done, because
   the sidecar cannot reliably know which host the origin pane's shell is on.
   The confirm dialog still does not show host.
3. **One write path into a pane.** Every route that types into a pane must go
   through `rex-blocks --type-command` (busy check, clear, empty-prompt check,
   read-back, never presses Enter). `blocks_pick` in `lua/rex_blocks.lua` used
   to write directly, bypassing all of it. Any new picker must reuse it.
4. **Truncated hook entries are never actionable.** `cmd_truncated` entries
   (hook cut at 2000 bytes) are omitted by `--list --json`, so a partial
   command cannot be typed or re-run.

## Open gaps (recorded, not hidden)

- `--type-command` end to end and the Lua picker were never run in a live Rex
  session, and `tests/lua_unit.lua` was not run for that fix. Only Rust unit
  tests cover the new logic. Verify in a throwaway session before relying on it.
- Host is not shown in the confirm dialog.

## Related classes to check in future reviews

Secret handling in history (redaction before display or typing), confirm-step
gaps, agent-detection false positives, partial writes, terminal restore on
exit/panic, and ledger schema drift (update `docs/LEDGER-SCHEMA.md` with any
field the code starts reading or filtering on).
