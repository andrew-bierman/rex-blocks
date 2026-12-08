#!/usr/bin/env bash
# Install into a throwaway config dir and HOME with NO_BUILD=1 (never compiles Rust),
# run twice, and assert idempotence and that init.lua is untouched.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
BASE="${HOME}/.cache/rex-blocks/tmp"
mkdir -p "$BASE"
T="$(mktemp -d "$BASE/install-test.XXXXXX")"
trap 'rm -rf "$T"' EXIT
fail() { echo "install.sh test: $*" >&2; exit 1; }

CFG="$T/rexcfg"; mkdir -p "$CFG"
printf -- '-- user line\n' > "$CFG/init.lua"
REV="$(git -C "$ROOT" rev-parse HEAD)"
run() { HOME="$T/home" REX_CONFIG_DIR="$CFG" REPO_URL="$ROOT" REF="$REV" NO_BUILD=1 bash "$ROOT/install.sh" 2>&1; }
mkdir -p "$T/home"

out1="$(run)"; out2="$(run)"
[ -f "$CFG/plugins/rex-blocks/lua/rex_blocks.lua" ] || fail "plugin not cloned"
[ "$(git -C "$CFG/plugins/rex-blocks" rev-parse HEAD)" = "$REV" ] || fail "wrong ref checked out"
[ "$(cat "$CFG/init.lua")" = "-- user line" ] || fail "init.lua was modified"
[ "$out1" = "$out2" ] || fail "re-run output differs (not idempotent)"
grep -q 'rex-ledger is not installed' <<<"$out1" || fail "missing rex-ledger warning"
grep -q 'rex_blocks").setup' <<<"$out1" || fail "snippet not printed"
grep -q 'is not on PATH' <<<"$out1" || fail "missing PATH warning"
grep -q 'Next: rex config reload' <<<"$out1" || fail "missing next step"
mkdir -p "$CFG/plugins/rex-ledger"
out3="$(run)"
grep -q 'rex-ledger found' <<<"$out3" || fail "rex-ledger not detected"
grep -q NO_BUILD <<<"$(bash "$ROOT/install.sh" --help)" || fail "--help"
echo "INSTALL_SH_OK"
