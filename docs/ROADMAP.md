# Rex Blocks go-live roadmap

**Linux x86-64 source preview is blocked.** On December 11, 2026 UTC, the verified candidate was main at `0a600d16bcc165187cb1fabc7a70b5feb0ef3bdb` (crate version `0.2.0`). The public installer defaults to the newest version tag. It selects `v0.2.0`, which resolves to `c4584d94c96bd519d8f4619d42a8737094b4b7c3` and declares crate version `0.1.0`. [Candidate manifest](https://github.com/andrew-bierman/rex-blocks/blob/0a600d16bcc165187cb1fabc7a70b5feb0ef3bdb/Cargo.toml) · [Published tag](https://github.com/andrew-bierman/rex-blocks/releases/tag/v0.2.0) · [Tagged manifest](https://github.com/andrew-bierman/rex-blocks/blob/c4584d94c96bd519d8f4619d42a8737094b4b7c3/Cargo.toml)

A pinned `REF` at the candidate SHA has isolated install and rollback proof with Rex `0.1.0-preview.22` at `a086db17db8d464627c77e3bb0be6d462668b0ac` (API 19), Ledger at `97467518d3a51d21c1b6ab774b2d752c77d9e3c9`, and Bash 5.3.20. The release owner must approve the full-SHA route or authorize a corrected public install ref, then record the supported Rex and Ledger pins and shell profile. The [release runbook](RELEASING.md) describes the historical `0.1.0` preview at `a38d4f7` and its example pins. Reuse its isolation procedure with the release owner's approved source, Rex version and API revision, and Ledger pins. Verify busy-pane behavior in the approved shell profile. [Pinned Ledger hook](https://github.com/andrew-bierman/rex-ledger/blob/97467518d3a51d21c1b6ab774b2d752c77d9e3c9/hooks/ledger.sh)

## Launch gates

| Order | Gate and tracking | Owner | Evidence required to close |
| --- | --- | --- | --- |
| 1 | Source install provenance and rollback (`rxbl-3a9eg`) | Release owner | Record the approved install ref and its resolved checkout SHA. In the isolated install, verify the manifest, installed binary version, and Lua from the same checkout. Restore the previous binary and Lua pair and record the rollback result. |
| 2 | Busy-pane behavior in the supported shell (`rxbl-gkgd`) | Rex Blocks maintainer, with the release owner approving the profile | Verify both rerun and type-command explicitly refuse a busy pane and deliver zero input bytes. Verify an idle rerun executes once and idle staging leaves the command unsubmitted. Record the profile and how the exhausted automatic dispatch will be handled. |
| 3 | Installed actions on API 19 with minimal PATH (`rxbl-1nlcw`) | Rex Blocks test maintainer | Run the committed `tests/minimal-path-e2e.py` unchanged on the supported tuple after fixing the API 19 invocation. Record all eight assertions and the runbook or CI location. |
| 4 | Live Ledger compatibility | Release verification owner | Carry forward the isolated live hook proof for the tested tuple. If the ref, Rex, Ledger or supported configuration changes, verify both exit codes, the expected session and block scope, and both rows in the installed `blocks_open` split. |
| 5 | Roadmap publication and release sign-off | Roadmap publisher, authorized maintainer, and release owner | Record the canonical roadmap PR, green CI on its head, the merge SHA, and the merged contributor note. The release owner records the go-live decision and time after the applicable gates pass. |

## Release evidence

- Candidate [CI](https://github.com/andrew-bierman/rex-blocks/actions/runs/48474406830/job/148906307388) passed Rust formatting, locked Clippy, Rust tests, and the isolated installer fixture. The fixture ran with `NO_BUILD=1` and verified checkout selection and idempotence. The prior full-SHA install produced the `0.2.0` binary and matching Lua, restored the previous pair, and rendered fresh Ledger rows. [Release runbook](RELEASING.md)
- The candidate passed busy-pane and zero-input checks with clean Bash and system Bash login in a clean home. The December 7 run on `a38d4f7` failed the busy-process assertion under the historical personal startup profile. The release owner still needs to set the supported shell boundary.
- The committed API 19 minimal-PATH harness stopped at `rex new --env`. An isolated diagnostic that passed the environment assignment through the pane command reached and passed eight assertions. The committed harness proof stays open with `rxbl-1nlcw`. [Candidate harness](https://github.com/andrew-bierman/rex-blocks/blob/0a600d16bcc165187cb1fabc7a70b5feb0ef3bdb/tests/minimal-path-e2e.py)
- From the Rex Blocks rig, run `gc bd show rxbl-vfkht --json` and open `evidence-inventory.md` in the factory artifact directory given by `gc.var.artifact_root`. The December 11 inventory includes the raw receipt references. It also records the installer, minimal-PATH and Lua hardening already shipped, and the reconciliation with earlier roadmap evidence. [Contributor notes](../AGENTS.md)

## Queue and follow-up

The December 11 inventory found zero distinct new launch blockers against a minimum of three. The release owner owns that shortfall. The release provenance and API 19 proof already have independent `gasgrid-auto` entries. The busy-pane gap has its own entry with automatic attempts exhausted. The earlier smoke work overlaps the isolated smoke shipped in [PR #2](https://github.com/andrew-bierman/rex-blocks/pull/2).

The release owner decides whether attached picker behavior, system clipboard, or other platforms belong in a later slice. The Linux source route uses the [existing installer](../README.md#install).
