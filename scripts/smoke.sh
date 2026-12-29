#!/usr/bin/env bash
# Live smoke test against a running Rex server, in a throwaway session labelled
# "polish-rex-blocks" that this script creates and kills. It never touches other
# sessions, user XDG state, or the real Wayland clipboard, and opens no windows
# on a desktop (the session has no client of its own).
#
#   mise run smoke
#
# Note: `rex send-key Y` arrives as lowercase y, so shifted keys are sent with
# `rex send` (literal text) instead.
set -euo pipefail
cd "$(dirname "$0")/.."
BIN=${REX_BLOCKS_BIN:-$PWD/target/release/rex-blocks}
fail() { echo "FAIL: $*" >&2; exit 1; }

command -v rex >/dev/null 2>&1 || fail "rex CLI not found on PATH"
[ -x "$BIN" ] || fail "missing binary $BIN (run cargo build --release or mise run smoke)"
rex session ls >/dev/null 2>&1 || fail "no running Rex server reachable via rex CLI"

BASE_TMP="${TMPDIR:-${XDG_CACHE_HOME:-$HOME/.cache}/rex-blocks/tmp}"
mkdir -p "$BASE_TMP"
SMOKE_DIR=$(mktemp -d "${BASE_TMP}/rex-blocks-smoke.XXXXXX")
S=""
cleanup() {
  if [ -n "$S" ]; then
    rex session kill "$S" >/dev/null 2>&1 || true
  fi
  rm -rf "$SMOKE_DIR"
}
trap cleanup EXIT

export XDG_CACHE_HOME="$SMOKE_DIR/cache"
export XDG_DATA_HOME="$SMOKE_DIR/data"
export TMPDIR="$SMOKE_DIR/tmp"
D="$SMOKE_DIR/smoke"
mkdir -p "$XDG_CACHE_HOME" "$XDG_DATA_HOME" "$TMPDIR" "$SMOKE_DIR/bin" "$D"

WL_CALLS="$SMOKE_DIR/wl-copy.calls"
WL_PAYLOAD="$SMOKE_DIR/wl-copy.payload"
cat > "$SMOKE_DIR/bin/wl-copy" <<EOF
#!/usr/bin/env bash
set -euo pipefail
printf '%s\n' "\$*" >> "$WL_CALLS"
cat > "$WL_PAYLOAD"
EOF
chmod +x "$SMOKE_DIR/bin/wl-copy"
export PATH="$SMOKE_DIR/bin:$PATH"

WRAPPER="$SMOKE_DIR/bin/rex-blocks-smoke"
cat > "$WRAPPER" <<EOF
#!/usr/bin/env bash
export PATH="$SMOKE_DIR/bin:\$PATH"
export XDG_CACHE_HOME="$XDG_CACHE_HOME"
export XDG_DATA_HOME="$XDG_DATA_HOME"
export TMPDIR="$TMPDIR"
exec "$BIN" --wl-copy "\$@"
EOF
chmod +x "$WRAPPER"

# A plain bash with a `$ ` prompt, like tests/e2e_rex.py. The server's default shell is the
# user's own, and a themed prompt makes re-run refuse (it must read back an empty prompt).
NEW=$(rex session new polish-rex-blocks --json --keep-open --shell=none -- \
  /usr/bin/env PS1='$ ' /bin/bash --norc --noprofile)
S=$(python3 -c 'import sys,json;print(json.load(sys.stdin)["session_id"])' <<<"$NEW")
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

X=$(rex do init.lua --action blocks_open -s "$S" -b "$O" binary="$WRAPPER" ledger="$D/ledger.jsonl" --timeout 20s \
  | python3 -c 'import sys,json;print(json.load(sys.stdin)["block_id"])')
sleep 1
screen() { rex capture -s "$S" -b "$X" --trim; }
wait_screen() {
  local pat=$1
  for _ in $(seq 1 20); do
    if screen | grep -q "$pat"; then return 0; fi
    sleep 0.25
  done
  return 1
}
# Like wait_screen, for the origin pane: a re-run takes several rex calls, so a fixed sleep
# fails on a busy machine. Extra grep flags go before the pattern.
wait_origin() {
  for _ in $(seq 1 40); do
    if rex capture -s "$S" -b "$O" --trim | grep -q "$@"; then return 0; fi
    sleep 0.25
  done
  return 1
}
# Single characters are typed literally (so Y stays Y); names are sent as key presses.
key() {
  if [ "${#1}" -eq 1 ]; then rex send -s "$S" -b "$X" "$1"
  else rex send-key -s "$S" -b "$X" "$(tr A-Z a-z <<<"$1")"; fi
  sleep 0.3
}

wait_screen "echo smoke-one" || fail "blocks not listed"
python3 - "$O" "$S" >> "$D/ledger.jsonl" <<'PY'
import sys, json, time
print(json.dumps(dict(ts=time.time(), exit=0, cmd="echo appended-live", rex_block=sys.argv[1], snippet="appended-live")))
PY
wait_screen "echo appended-live" || fail "live tail did not pick up an appended entry"

key G; key k; key Enter; wait_screen "live capture (heuristic" || fail "no live capture for entry without snippet"
key Escape; key f; wait_screen "make test" || fail "failed filter"; key f
key G; key r; wait_screen "Re-run" || fail "no confirm prompt"; key y
wait_origin "appended-live" || fail "re-run did not reach origin pane"
# Re-run must not merge with text already typed at the prompt (regression: it once
# executed "echo PARTIAL echo RERUN-CMD"). Type partial input, then re-run and
# check the exact command that ran.
append_entry() { python3 - "$O" "$S" "$1" >> "$D/ledger.jsonl" <<'PY'
import sys, json, time
print(json.dumps(dict(ts=time.time(), exit=0, cmd=sys.argv[3], rex_block=sys.argv[1])))
PY
}
append_entry "echo rerun-exact"
wait_screen "echo rerun-exact" || fail "new entry not listed"
rex send -s "$S" -b "$O" 'echo PARTIAL '
key G
key r; wait_screen "CURRENT directory" || fail "confirm prompt does not mention the directory"
key y
wait_origin -x 'rerun-exact' || fail "re-run with partial input did not run the exact command"
OUT=$(rex capture -s "$S" -b "$O" --trim)
grep -q 'PARTIAL' <<<"$OUT" && fail "partial input leaked into the re-run command"

# A command longer than the pane is wide wraps on the screen. The live capture must still find
# it, and re-run must read it back as one line. A Rex without `capture --unwrap` can do neither.
if grep -q -- --unwrap <<<"$(rex capture --help 2>&1 || true)"; then
  # The marker is computed, so only output holds `wrapped-42-done`, never the command itself.
  LONG=": wrap-pad$(printf ' pad%03d' $(seq 1 30)); echo wrapped-\$((40+2))-done"
  rex send -s "$S" -b "$O" "$LONG"; rex send-key -s "$S" -b "$O" enter
  wait_origin -x 'wrapped-42-done' || fail "long command did not run in the origin pane"
  grep -qF -- "$LONG" <<<"$(rex capture -s "$S" -b "$O" --trim)" && fail "the long command did not wrap, so this checks nothing"
  append_entry "$LONG"
  wait_screen "wrap-pad" || fail "long entry not listed"
  key G; key Enter
  wait_screen "live capture (heuristic" || fail "no live capture for a wrapped command"
  wait_screen "wrapped-42-done" || fail "live capture of a wrapped command lacks its output: $(screen)"
  grep -q "command not found" <<<"$(screen)" && fail "wrapped command not found in the live capture"
  key r; wait_screen "Re-run" || fail "no confirm prompt for a wrapped command"; key y
  RUNS=0
  for _ in $(seq 1 40); do
    RUNS=$(rex capture -s "$S" -b "$O" --trim | grep -cx 'wrapped-42-done' || true)
    if [ "$RUNS" -ge 2 ]; then break; fi
    sleep 0.25
  done
  [ "$RUNS" -ge 2 ] || fail "wrapped command was not re-run: $(screen)"
  key Escape
else
  echo "SKIP wrapped command: this rex capture has no --unwrap"
fi

# Busy refusal: a foreground program owns the pane, so re-run must refuse.
append_entry "echo busy-should-not-run"
wait_screen "echo busy-should-not-run" || fail "busy entry not listed"
rex send -s "$S" -b "$O" 'sleep 30'; rex send-key -s "$S" -b "$O" enter; sleep 1
key G; key r; key y
wait_screen "not re-running" || fail "busy pane was not refused"
rex send-key -s "$S" -b "$O" ctrl+c; sleep 0.5
grep -qx 'busy-should-not-run' <<<"$(rex capture -s "$S" -b "$O" --trim)" && fail "busy re-run typed anyway"

# Clipboard copy handoff via fake wl-copy shim: Y copies command, y copies snippet.
key G; key Y
wait_screen "via OSC 52" || fail "Y copy did not update status line"
for _ in $(seq 1 20); do
  [ -f "$WL_CALLS" ] && [ "$(wc -l < "$WL_CALLS")" -ge 1 ] && break
  sleep 0.1
done
[ "$(cat "$WL_PAYLOAD" 2>/dev/null || true)" = "echo busy-should-not-run" ] || fail "Y copied wrong command payload: $(cat "$WL_PAYLOAD" 2>/dev/null || true)"
[ "$(wc -l < "$WL_CALLS" 2>/dev/null || echo 0)" -eq 1 ] || fail "expected 1 wl-copy call after Y"

key g; key y
wait_screen "via OSC 52" || fail "y copy did not update status line"
for _ in $(seq 1 20); do
  [ -f "$WL_CALLS" ] && [ "$(wc -l < "$WL_CALLS")" -ge 2 ] && break
  sleep 0.1
done
[ "$(cat "$WL_PAYLOAD" 2>/dev/null || true)" = "smoke-one" ] || fail "y copied wrong snippet payload: $(cat "$WL_PAYLOAD" 2>/dev/null || true)"
[ "$(wc -l < "$WL_CALLS" 2>/dev/null || echo 0)" -eq 2 ] || fail "expected 2 wl-copy calls after y"

key o; wait_screen "focused the origin" || fail "jump"
key q; sleep 1
# Full IDs: the default listing shortens them, so a match could never be found.
OPEN=$(rex block ls -s "$S" -q --short=false) || fail "block ls"
grep -qxF "$X" <<<"$OPEN" && fail "sidecar still open after q"

# --list --json and --type-command staging handoff (blocks_pick backend).
LIST_JSON=$("$BIN" --list --json --session "$S" --origin "$O" --ledger "$D/ledger.jsonl")
python3 - "$LIST_JSON" <<'PY' || fail "--list --json output invalid or missing expected commands"
import sys, json
rows = [json.loads(line) for line in sys.argv[1].splitlines() if line.strip()]
cmds = {r["cmd"] for r in rows}
assert "echo smoke-one" in cmds and "make test" in cmds, f"unexpected cmds: {cmds}"
PY
"$BIN" --type-command "echo staged-handoff" --session "$S" --origin "$O"
STAGED=$(rex capture -s "$S" -b "$O" --trim)
grep -q "echo staged-handoff" <<<"$STAGED" || fail "--type-command did not stage command on origin prompt"
grep -qx "staged-handoff" <<<"$STAGED" && fail "--type-command executed command instead of staging without Enter"
rex send-key -s "$S" -b "$O" ctrl+c; sleep 0.3

echo "smoke OK (session $S killed on exit)"
