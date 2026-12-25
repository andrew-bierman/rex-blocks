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
[ "$out1" = "$out2" ] || { diff <(printf %s "$out1") <(printf %s "$out2") >&2 || true; fail "re-run output differs (not idempotent)"; }
grep -q 'rex-ledger is not installed' <<<"$out1" || fail "missing rex-ledger warning"
grep -q 'rex_blocks").setup' <<<"$out1" || fail "snippet not printed"
grep -qF "package.path = \"$CFG/plugins/rex-blocks/lua/?.lua;\"" <<<"$out1" || fail "snippet ignores REX_CONFIG_DIR"
# Default location: the snippet stays portable through os.getenv("HOME").
outd="$(env -u XDG_CONFIG_HOME HOME="$T/homed" REPO_URL="$ROOT" REF="$REV" NO_BUILD=1 bash "$ROOT/install.sh" 2>&1)"
grep -qF 'package.path = "" .. os.getenv("HOME") .. "/.config/rex/plugins/rex-blocks/lua/?.lua;" .. package.path' <<<"$outd" || fail "default snippet changed"
grep -q 'is not on PATH' <<<"$out1" || fail "missing PATH warning"
grep -qx 'Next: rex config reload && rex config check' <<<"$out1" || fail "missing next step"
# Rex reads $XDG_CONFIG_HOME/rex, so that is where the default goes when it is set.
outx="$(HOME="$T/homed" XDG_CONFIG_HOME="$T/xdg" REPO_URL="$ROOT" REF="$REV" NO_BUILD=1 bash "$ROOT/install.sh" 2>&1)"
grep -qF "Add this to $T/xdg/rex/init.lua" <<<"$outx" || fail "XDG_CONFIG_HOME ignored"
# A relative REX_CONFIG_DIR still prints an absolute package.path.
outr="$(cd "$T" && HOME="$T/home" REX_CONFIG_DIR=rel REPO_URL="$ROOT" REF="$REV" NO_BUILD=1 bash "$ROOT/install.sh" 2>&1)"
grep -qF "package.path = \"$T/rel/plugins/rex-blocks/lua/?.lua;\"" <<<"$outr" || fail "relative REX_CONFIG_DIR printed a relative path"
mkdir -p "$CFG/plugins/rex-ledger"
out3="$(run)"
grep -q 'rex-ledger found' <<<"$out3" || fail "rex-ledger not detected"
grep -q NO_BUILD <<<"$(bash "$ROOT/install.sh" --help)" || fail "--help"
# REF unset: newest v* tag wins; branch REF: re-run follows origin.
UP="$T/upstream"; git init -q -b main "$UP"
g() { git -C "$UP" -c user.name=t -c user.email=t@t "$@"; }
cp "$ROOT/lua/rex_blocks.lua" "$UP/" 2>/dev/null || echo x > "$UP/f"
g add -A; g commit -qm one; g tag v0.1.0
C2="$T/cfg2"; mkdir -p "$C2"
inst() { HOME="$T/home" REX_CONFIG_DIR="$C2" REPO_URL="$UP" NO_BUILD=1 "$@" bash "$ROOT/install.sh" >/dev/null 2>&1; }
head_of() { git -C "$C2/plugins/rex-blocks" rev-parse HEAD; }
inst env -u REF
[ "$(head_of)" = "$(g rev-parse v0.1.0)" ] || fail "unset REF: not on v0.1.0"
echo y > "$UP/f"; g add -A; g commit -qm two; g tag v0.2.0; echo z > "$UP/f"; g commit -qam three
inst env -u REF
[ "$(head_of)" = "$(g rev-parse v0.2.0)" ] || fail "unset REF: did not move to newest tag"
inst env REF=main
[ "$(head_of)" = "$(g rev-parse main)" ] || fail "branch REF: not on main"
echo w > "$UP/f"; g commit -qam four
inst env REF=main
[ "$(head_of)" = "$(g rev-parse main)" ] || fail "branch REF: re-run did not pick up new commit"
# A tag re-pointed upstream is followed instead of aborting the fetch.
g tag -f v0.2.0 main >/dev/null
inst env -u REF || fail "re-run failed after an upstream tag moved"
[ "$(head_of)" = "$(g rev-parse main)" ] || fail "moved tag: not on the new commit"

# Piped into bash (curl | bash style), including --help.
C3="$T/cfg3"; mkdir -p "$C3"
HOME="$T/home" REX_CONFIG_DIR="$C3" REPO_URL="$UP" REF=main NO_BUILD=1 bash < "$ROOT/install.sh" >/dev/null 2>&1 || fail "piped install failed"
[ -d "$C3/plugins/rex-blocks/.git" ] || fail "piped install did not clone"
grep -q NO_BUILD <<<"$(bash -s -- --help < "$ROOT/install.sh")" || fail "piped --help"
echo "INSTALL_SH_OK"
