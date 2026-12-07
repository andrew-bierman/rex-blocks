# Rex Blocks go-live roadmap

**Go-live is blocked.** The December 6, 2026 target of 8 a.m. Mountain Time (15:00 UTC) was missed. This snapshot was recorded at 2026-12-07 01:39:10 UTC. The release owner will record completion after the gates below are satisfied.

The [verified main baseline](https://github.com/andrew-bierman/rex-blocks/tree/a38d4f7ad668375e0e07fad8dfd4371e361630ca) is `a38d4f7`. The release route is a Linux source install with Rex `0.1.0-preview.22` (API revision 19) and the [verified Ledger hook](https://github.com/andrew-bierman/rex-ledger/blob/97467518d3a51d21c1b6ab774b2d752c77d9e3c9/hooks/ledger.sh). See the [release runbook](RELEASING.md) and [contributor notes](../AGENTS.md).

## Shipped

| Change | Evidence |
| --- | --- |
| Source preview install and usage instructions | [Merged PR #1](https://github.com/andrew-bierman/rex-blocks/pull/1) |
| Isolated live smoke via `mise run smoke` | [Merged PR #2](https://github.com/andrew-bierman/rex-blocks/pull/2) |
| Fresh Bash Ledger compatibility fixture | [Merged PR #3](https://github.com/andrew-bierman/rex-blocks/pull/3) |
| Re-run protection for truncated and partially entered commands | [Guard implementation](https://github.com/andrew-bierman/rex-blocks/commit/7e9d5e5) and [guard tests at the baseline](https://github.com/andrew-bierman/rex-blocks/blob/a38d4f7ad668375e0e07fad8dfd4371e361630ca/src/app.rs) |

The starting inventory had zero open PRs, issues, or milestones. GitHub reported no active rules or required checks on `main` and no Actions workflows. The publisher should confirm the rules and the check state again on the roadmap PR's head. [Open PRs](https://github.com/andrew-bierman/rex-blocks/pulls) · [Branch rules](https://github.com/andrew-bierman/rex-blocks/rules)

## Launch gates

| Order | Gate | State and exit criterion |
| --- | --- | --- |
| 1 | Verify busy-pane behavior with the release shell profile | The isolated smoke passed with a clean Bash 5 prompt. With the default login profile and the same pinned Rex CLI, the busy-pane assertion failed. The Rex Blocks maintainer owns `rxbl-gkgd`. Capture the foreground-process response, prove the busy origin receives no staging input, and record the result and supported configuration. |
| 2 | Publish the roadmap and reconfirm the release revision | The build-basic publisher opens the documentation PR. The authorized maintainer confirms applicable local checks and current GitHub rules, merges the PR, and records the canonical URL in the originating rig bead. After any product changes, rerun the affected proofs at the merged revision. The release owner records the go-live time once both gates clear. |

Rust formatting, locked Clippy, and all 60 Rust tests passed. Both Lua checks passed. The isolated source install produced `rex-blocks 0.1.0` and registered both Blocks actions. The fresh Ledger fixture passed and a dedicated Rex pane produced real rows that the installed sidecar displayed.

For the verification results and command logs, run `gc bd show rxbl-doku --json` from the `rex-blocks` rig. Open `evidence-inventory.md` in the directory given by the workflow's `gc.var.artifact_root` metadata.

The dispatch inventory found one confirmed new launch task. The maintainer owns the shortfall against the three-task minimum. Run `gc bd show rxbl-gkgd` for the default-profile guard task and `gc bd show rxbl-32v` for the open smoke task that overlaps shipped PR #2.

## Follow-up

Client-side OSC 52 clipboard behavior, the interactive `blocks_pick` prompt, and live macOS and Windows runs remain follow-up coverage. The Linux source preview uses the [existing install path](../README.md#install).
