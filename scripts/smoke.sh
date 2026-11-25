#!/usr/bin/env bash
# Live smoke test against a running Rex server, in a throwaway session labelled
# "polish-rex-blocks" that this script creates and kills. It never touches other
# sessions and opens no windows on a desktop (the session has no client of its own).
#
#   cargo build --release && scripts/smoke.sh
#
# Note: `rex send-key Y` arrives as lowercase y, so shifted keys are sent with
# `rex send` (literal text) instead.
set -euo pipefail
cd "$(dirname "$0")/.."
BIN=$PWD/target/release/rex-blocks
D=${XDG_CACHE_HOME:-$HOME/.cache}/rex-blocks/smoke
mkdir -p "$D"
fail() { echo "FAIL: $*" >&2; exit 1; }

NEW=$(rex session new polish-rex-blocks --json --keep-open)
S=$(python3 -c 'import sys,json;print(json.load(sys.stdin)["session_id"])' <<<"$NEW")
trap 'rex session kill "$S" >/dev/null 2>&1 || true' EXIT
O=$(python3 -c 'import sys,json;print(json.load(sys.stdin)["initial_windows"][0]["block_ids"][0])' <<<"$NEW")

python3 - "$O" "$S" > "$D/ledger.jsonl" <<'PY'
import sys, json, time
b, s = sys.argv[1:3]; n = time.time() - 600
for r in [
  dict(ts=n, end=n+.2, exit=0, cwd="/", cmd="echo smoke-one", rex_block=b, rex_session=s, snippet="smoke-one"),
  dict(ts=n+5, end=n+9, exit=3, cwd="/var", cmd="make test", rex_block=b, rex_session=s, actor="agent", snippet="FAIL: thing"),
  dict(ts=n+20, end=n+21, exit=0, cwd="/", cmd="echo smoke-live", rex_block=b, rex_session=s)]:
    print(json.dumps(r))
PY
rex send -s "$S" -b "$O" 'echo smoke-live'; rex send-key -s "$S" -b "$O" enter; sleep 1

X=$(rex do init.lua --action blocks_open -s "$S" -b "$O" binary="$BIN" ledger="$D/ledger.jsonl" --timeout 20s \
  | python3 -c 'import sys,json;print(json.load(sys.stdin)["block_id"])')
sleep 1
screen() { rex capture -s "$S" -b "$X" --trim; }
# Single characters are typed literally (so Y stays Y); names are sent as key presses.
key() {
  if [ "${#1}" -eq 1 ]; then rex send -s "$S" -b "$X" "$1"
  else rex send-key -s "$S" -b "$X" "$(tr A-Z a-z <<<"$1")"; fi
  sleep 0.5
}

screen | grep -q "echo smoke-one" || fail "blocks not listed"
python3 - "$O" "$S" >> "$D/ledger.jsonl" <<'PY'
import sys, json, time
print(json.dumps(dict(ts=time.time(), exit=0, cmd="echo appended-live", rex_block=sys.argv[1], snippet="appended-live")))
PY
sleep 1.5; screen | grep -q "echo appended-live" || fail "live tail did not pick up an appended entry"

key G; key k; key Enter; screen | grep -q "live capture (heuristic" || fail "no live capture for entry without snippet"
key Escape; key f; screen | grep -q "make test" || fail "failed filter"; key f
key G; key r; screen | grep -q "Re-run" || fail "no confirm prompt"; key y
sleep 1; rex capture -s "$S" -b "$O" --trim | grep -q "appended-live" || fail "re-run did not reach origin pane"
# Re-run must not merge with text already typed at the prompt (regression: it once
# executed "echo PARTIAL echo RERUN-CMD"). Type partial input, then re-run and
# check the exact command that ran.
append_entry() { python3 - "$O" "$S" "$1" >> "$D/ledger.jsonl" <<'PY'
import sys, json, time
print(json.dumps(dict(ts=time.time(), exit=0, cmd=sys.argv[3], rex_block=sys.argv[1])))
PY
}
append_entry "echo rerun-exact"; sleep 1.5
rex send -s "$S" -b "$O" 'echo PARTIAL '
key G; screen | grep -q "echo rerun-exact" || fail "new entry not listed"
key r; screen | grep -q "CURRENT directory" || fail "confirm prompt does not mention the directory"
key y; sleep 2.5
OUT=$(rex capture -s "$S" -b "$O" --trim)
grep -qx 'rerun-exact' <<<"$OUT" || fail "re-run with partial input did not run the exact command"
grep -q 'PARTIAL' <<<"$OUT" && fail "partial input leaked into the re-run command"

# Busy refusal: a foreground program owns the pane, so re-run must refuse.
append_entry "echo busy-should-not-run"; sleep 1.5
rex send -s "$S" -b "$O" 'sleep 30'; rex send-key -s "$S" -b "$O" enter; sleep 1
key G; key r; key y; sleep 1
screen | grep -q "not re-running" || fail "busy pane was not refused"
rex send-key -s "$S" -b "$O" ctrl+c; sleep 0.5
grep -qx 'busy-should-not-run' <<<"$(rex capture -s "$S" -b "$O" --trim)" && fail "busy re-run typed anyway"
key o; screen | grep -q "focused the origin" || fail "jump"
key q; sleep 1
rex block ls -s "$S" | grep -q "${X##*-}" && fail "sidecar still open after q"
echo "smoke OK (session $S killed on exit)"
