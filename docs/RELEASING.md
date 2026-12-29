# Release Rex Blocks

Rex Blocks 0.1.0 ships as a Linux source install. The supported preview uses Rex `0.1.0-preview.22` (API revision 19), the Rust toolchain pinned in [mise.toml](../mise.toml), and the rex-ledger Bash hook. Follow the launch decision in the [roadmap](ROADMAP.md). The [GitHub releases](https://github.com/andrew-bierman/rex-blocks/releases) and [Actions](https://github.com/andrew-bierman/rex-blocks/actions) inventories were empty at the roadmap snapshot. The repository has no Apple or TestFlight release configuration.

## Verify minimal PATH on Linux x86-64

Run the committed E2E harness from a clean worktree at the candidate commit. Use the direct Rex `0.1.0-preview.22` executable (API revision 19), named `rex`, and put its directory first on the caller's PATH. Run this proof before setting up the smoke endpoint wrapper below. Use a short SSD-backed `TMPDIR` so the harness's Unix socket path fits the platform limit.

```bash
rex_bin=$(realpath /absolute/path/to/preview.22/rex)
export PATH="${rex_bin%/*}:$PATH"
mkdir -p "$HOME/.cache"
TMPDIR=$(mktemp -d "$HOME/.cache/rb-e2e.XXXXXX")
export TMPDIR CARGO_BUILD_JOBS=3

git rev-parse HEAD
command -v rex
rex version
sha256sum "$rex_bin"
mise trust
mise exec -- cargo build --locked &&
REX_BLOCKS_BIN="$PWD/target/debug/rex-blocks" python3 -I tests/minimal-path-e2e.py
```

Record the full combined output and both exit statuses. The harness reports its isolated server's endpoint, PID, API revision, and `PATH=/usr/bin:/bin`, followed by eight individual results. Keep the E2E transcript distinct from the `mise run install-test` receipt. The correcting PR holds links to the exact-commit transcript and CI. [Find the correcting PR](https://github.com/andrew-bierman/rex-blocks/pulls?q=is%3Apr+in%3Abody+rxbl-1nlcw).

## Build and verify an isolated install

Start in a dedicated worktree at the candidate commit. Keep its commit and Lua plugin paired with the binary you build. Export the exact Ledger checkout you intend to verify in `REX_LEDGER_SOURCE`. The [verified Ledger revision](https://github.com/andrew-bierman/rex-ledger/tree/97467518d3a51d21c1b6ab774b2d752c77d9e3c9) is the starting point for reproducing the roadmap proof.

```bash
mkdir -p "$HOME/.cache/rex-blocks"
proof=$(mktemp -d "$HOME/.cache/rex-blocks/release.XXXXXX")
mkdir -p "$proof"/{bin,cache,config,data,ledger,runtime,state,tmp}
export TMPDIR="$proof/tmp"
git rev-parse HEAD
git -C "$REX_LEDGER_SOURCE" rev-parse HEAD
bash --version
mise trust
mise run check
mise exec -- cargo build --locked
python3 -I tests/fresh-ledger.py target/debug/rex-blocks "$REX_LEDGER_SOURCE/hooks/ledger.sh"
mise exec -- cargo install --path . --locked --root "$proof/prefix"
"$proof/prefix/bin/rex-blocks" --version
```

Create `$proof/config/init.lua` with absolute paths for `SOURCE` and `PROOF`.

```lua
package.path = "SOURCE/lua/?.lua;" .. package.path
require("rex_blocks").setup{
  binary = "PROOF/prefix/bin/rex-blocks",
  ledger = "PROOF/ledger",
}
```

Run the test server as a background job in an agent-owned shell. Record its PID and verify the listening endpoint, PID, and API revision with `server status --json` before running server-side commands. Use a short socket path so it fits the Unix socket path limit. Set `REX_BLOCKS_REX` explicitly because Rex panes
can resolve a different CLI through their shell startup files. The `unix://` prefix followed by an absolute path gives the three slashes Rex expects.

```bash
chmod 700 "$proof/runtime"
rex_bin=$(command -v rex)
export REX_BLOCKS_PROOF_ENDPOINT="unix://$proof/runtime/rex.sock"
export XDG_CACHE_HOME="$proof/cache" XDG_CONFIG_HOME="$proof/config"
export XDG_DATA_HOME="$proof/data" XDG_RUNTIME_DIR="$proof/runtime"
export XDG_STATE_HOME="$proof/state"
unset REX_SERVER REX_SESSION REX_BLOCK REX_CLIENT REX_CONFIG
export REX_BLOCKS_PROOF_REX="$rex_bin"
export REX_BLOCKS_PROOF_DIR="$proof"
cat > "$proof/config/smoke-bashrc" <<'SH'
export HISTFILE="$REX_BLOCKS_PROOF_DIR/state/smoke-bash-history"
PS1='rex-smoke$ '
set -o emacs
SH
cat > "$proof/bin/rex" <<'SH'
#!/usr/bin/bash
set -eu
test -S "${REX_BLOCKS_PROOF_ENDPOINT#unix://}"
cli=("$REX_BLOCKS_PROOF_REX" --autostart=false -S "$REX_BLOCKS_PROOF_ENDPOINT")
if [[ ${1:-} == session && ${2:-} == new && ${3:-} == polish-rex-blocks ]]; then
  exec "${cli[@]}" "$@" --shell=none -- /usr/bin/bash --noprofile \
    --rcfile "$REX_BLOCKS_PROOF_DIR/config/smoke-bashrc" -i
fi
exec "${cli[@]}" "$@"
SH
chmod +x "$proof/bin/rex"
export PATH="$proof/bin:$PATH"
export REX_BLOCKS_REX="$proof/bin/rex"

"$rex_bin" server run --listen "$REX_BLOCKS_PROOF_ENDPOINT" \
  --config "$proof/config/init.lua" --state-dir "$proof/state" --restore=false \
  > "$proof/server.log" 2>&1 &
proof_pid=$!
```

Once the test socket exists, run this block from the source worktree. If any check fails, stop and resolve the failure before proceeding to the live hook check.

```bash
(
  set -o pipefail
  rex version &&
    rex server status --json | jq -e --arg endpoint "$REX_BLOCKS_PROOF_ENDPOINT" \
      --argjson pid "$proof_pid" 'select(.endpoint == $endpoint and .pid == $pid and .api_revision == 19)' &&
    rex config check "$proof/config/init.lua" &&
    rex actions --json | jq -e '
      [.. | objects | .name? | select(. == "blocks_open" or . == "blocks_pick")]
      | sort == ["blocks_open", "blocks_pick"]
    ' &&
    mise run lua-check &&
    mise run lua-test &&
    mise run smoke
)
```

The wrapper gives the smoke session a clean Bash 5 prompt. With the default
login profile, the busy-pane assertion failed. The
[launch gate](ROADMAP.md#launch-gates) tracks verification of whether the
busy pane received staging input.

The smoke uses synthetic rows. To verify the live hook, open a fresh Bash 5 pane on the test server. Source the pinned hook with `REX_LEDGER_DIR` set to the isolated Ledger directory. Run `echo rex-blocks-fresh-pane` and `false`, then check the daily JSONL for the pane's `block` and `session` and exit codes 0 and 1. Confirm the installed sidecar shows both records with `--list --origin BLOCK --session SESSION --ledger "$proof/ledger"`. Run `rex do blocks_open -s SESSION -b BLOCK` and confirm the split shows the recorded commands. End the dedicated test session and stop the recorded test server PID.

## Publish

Nobody edits a version number. When a merge to `main` contains a fix or a feature, and the CI and PixelGUI workflows pass on that commit, [version.yml](../.github/workflows/version.yml) tags the next version. It then starts the [release workflow](../.github/workflows/release.yml), which reruns CI on the tag and creates a GitHub release with generated notes, and the PixelGUI workflow. The PixelGUI tests run on Linux for PRs and `main`; when the workflow is started on the tag, it also builds and tests the macOS binary and uploads it as a run artifact. `install.sh` picks up the new tag, so complete the checks on this page before merging.

- A feature or a breaking change raises the minor number, and any other change that ships raises the patch. Merges with only docs, tests or CI commits release nothing. The commit subjects decide: see the [table](https://github.com/andrew-bierman/.github#versionyml).
- The version in `Cargo.toml` and `Cargo.lock` reads `0.0.0` on branches, and the real number in the tag. A binary that reports `0.0.0` was built from a branch.
- To choose the next number yourself, raise `start` in [version.json](../.github/version.json) in a PR.
- If a workflow fails on `main`, rerun it and then rerun the Version job, or merge a fix: the next tag covers both merges.

## Install or recover

After the roadmap gates are satisfied, use the pinned source commit and the [README installation instructions](../README.md#install). Retain the previously verified source checkout, binary, and Rex configuration before changing the active install. To recover, point `package.path` and `binary` back to the matching prior checkout and binary. On the intended server, check the restored configuration, reload it, and confirm both Blocks actions and a Ledger-backed split. For the preview baseline, the verified source pair is [Rex Blocks `a38d4f7`](https://github.com/andrew-bierman/rex-blocks/tree/a38d4f7ad668375e0e07fad8dfd4371e361630ca) and [rex-ledger `9746751`](https://github.com/andrew-bierman/rex-ledger/tree/97467518d3a51d21c1b6ab774b2d752c77d9e3c9).
