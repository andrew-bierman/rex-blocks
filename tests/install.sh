#!/usr/bin/env bash
# Install into a throwaway config dir and HOME with NO_BUILD=1 (never compiles Rust),
# run twice, and assert idempotence and that init.lua is untouched.
set -euo pipefail
# Run from a git hook, these would point the fixture's git commands at the real repository.
unset GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE GIT_COMMON_DIR GIT_OBJECT_DIRECTORY GIT_PREFIX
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

# A mistyped REF that names a file is not "checked out" as a path and reported installed.
if inst env REF=f; then fail "a path was accepted as REF"; fi

# A prerelease is not the latest release, and version order is numeric.
g tag v0.9.0 v0.1.0; g tag v0.10.0 main; echo rc > "$UP/f"; g commit -qam rc; g tag v0.11.0-rc.1
inst env -u REF
[ "$(head_of)" = "$(g rev-parse v0.10.0)" ] || fail "unset REF: not on the newest stable tag"
# A release withdrawn upstream is not installed from the copy left in the checkout.
g tag -d v0.10.0 >/dev/null
inst env -u REF
[ "$(head_of)" = "$(g rev-parse v0.9.0)" ] || fail "withdrawn tag still installed"
# A branch replaced by one nested under its name does not block the fetch.
g branch topic; inst env REF=topic; g branch -D topic >/dev/null; g branch topic/next
inst env REF=topic/next || fail "re-run failed after branch topic became topic/next"
# An explicit REPO_URL is used on a re-run too.
git clone -q "$UP" "$T/fork"
git -C "$T/fork" -c user.name=t -c user.email=t@t commit -q --allow-empty -m fork
HOME="$T/home" REX_CONFIG_DIR="$C2" REPO_URL="$T/fork" REF=main NO_BUILD=1 bash "$ROOT/install.sh" >/dev/null 2>&1
[ "$(head_of)" = "$(git -C "$T/fork" rev-parse HEAD)" ] || fail "REPO_URL ignored on re-run"
# A symlinked development checkout is left alone.
mkdir -p "$T/cfg4/plugins"; ln -s "$T/fork" "$T/cfg4/plugins/rex-blocks"
if HOME="$T/home" REX_CONFIG_DIR="$T/cfg4" NO_BUILD=1 bash "$ROOT/install.sh" >/dev/null 2>&1; then fail "symlinked checkout accepted"; fi
[ "$(git -C "$T/fork" symbolic-ref --short HEAD)" = main ] || fail "symlinked checkout was detached"

# Build step, with a sealed PATH: the real mise and cargo must not be reachable.
SB="$T/sealed"; mkdir -p "$SB"
for tool in bash git uname mkdir sed cat; do ln -s "$(command -v "$tool")" "$SB/$tool"; done
C5="$T/cfg 5"
build() { env -i HOME="$T/home" PATH="$SB" REX_CONFIG_DIR="$C5" REPO_URL="$UP" "$@" "$SB/bash" "$ROOT/install.sh" 2>&1; }
outn="$(build REF=v0.1.0)" || fail "install without a build tool failed"
grep -q 'neither mise nor cargo found' <<<"$outn" || fail "missing build tool not reported"
printf '#!%s\nprintf "%%s|" "$PWD" "$@" > "$HOME/cargo-args"\nexit "${STUB_RC:-0}"\n' "$SB/bash" > "$SB/cargo"; chmod +x "$SB/cargo"
build REF=v0.1.0 >/dev/null || fail "cargo-only install failed"
[ "$(cat "$T/home/cargo-args")" = "$C5/plugins/rex-blocks|install|--path|.|--locked|--root|$T/home/.local|" ] ||
  fail "cargo not used when mise is missing: $(cat "$T/home/cargo-args")"
# An upgrade that cannot build must not leave new Lua beside the old binary.
if outf="$(build REF=main STUB_RC=7)"; then fail "failed build exited 0"; fi
grep -q 'restored the previous checkout' <<<"$outf" || fail "failed build not explained: $outf"
[ "$(git -C "$C5/plugins/rex-blocks" rev-parse HEAD)" = "$(g rev-parse v0.1.0)" ] || fail "failed upgrade kept the new checkout"

# Neither must an upgrade interrupted while it builds (Ctrl+C signals the whole process group).
printf '#!%s\nkill -s "$STUB_SIGNAL" 0\nsleep 5\n' "$SB/bash" > "$SB/cargo"
ln -s "$(command -v sleep)" "$SB/sleep"
for sig in INT TERM HUP; do
  set -m # the background job gets its own process group, and does not ignore INT
  # Not through build(): its subshell would die of the signal while the installer still runs.
  env -i HOME="$T/home" PATH="$SB" REX_CONFIG_DIR="$C5" REPO_URL="$UP" REF=main STUB_SIGNAL="$sig" \
    "$SB/bash" "$ROOT/install.sh" > "$T/interrupted" 2>&1 &
  wait $! && rc=0 || rc=$?
  set +m
  [ "$rc" -ne 0 ] || fail "$sig: interrupted build exited 0"
  [ "$(git -C "$C5/plugins/rex-blocks" rev-parse HEAD)" = "$(g rev-parse v0.1.0)" ] ||
    fail "$sig: interrupted upgrade kept the new checkout: $(cat "$T/interrupted")"
done
# The snippet names the ledger the hook writes to.
grep -qF 'ledger = "~/.local/share/rex-ledger"' <<<"$outn" || fail "default ledger changed"
grep -qF "ledger = \"$T/data/rex-ledger\"" <<<"$(build REF=v0.1.0 NO_BUILD=1 XDG_DATA_HOME="$T/data")" ||
  fail "snippet ignores XDG_DATA_HOME"
grep -qF "ledger = \"$T/led\"" <<<"$(build REF=v0.1.0 NO_BUILD=1 XDG_DATA_HOME="$T/data" REX_LEDGER_DIR="$T/led")" ||
  fail "snippet ignores REX_LEDGER_DIR"
# A quote or backslash in a path must not end the Lua string it is printed in.
odd='q"b\s'; lua_odd='q\"b\\s'
outq="$(build REF=v0.1.0 NO_BUILD=1 REX_CONFIG_DIR="$T/$odd" REX_LEDGER_DIR="$T/$odd")"
grep -qF "package.path = \"$T/$lua_odd/plugins/rex-blocks/lua/?.lua;\" .. package.path" <<<"$outq" || fail "package.path not escaped: $outq"
grep -qF "ledger = \"$T/$lua_odd\"," <<<"$outq" || fail "ledger path not escaped: $outq"
outq="$(build REF=v0.1.0 NO_BUILD=1 REX_CONFIG_DIR="$T/home/$odd")"
grep -qF ".. \"/$lua_odd/plugins/rex-blocks/lua/?.lua;\"" <<<"$outq" || fail "path under HOME not escaped: $outq"

# Run from a git hook, GIT_DIR names the user's repository. It must be left alone.
git clone -q "$UP" "$T/bystander"
was="$(git -C "$T/bystander" symbolic-ref HEAD) $(git -C "$T/bystander" rev-parse HEAD)"
build REF=v0.1.0 NO_BUILD=1 REX_CONFIG_DIR="$T/cfg6" >/dev/null
build REF=v0.2.0 NO_BUILD=1 REX_CONFIG_DIR="$T/cfg6" GIT_DIR="$T/bystander/.git" GIT_INDEX_FILE="$T/bystander/.git/index" >/dev/null ||
  fail "install with GIT_DIR set failed"
[ "$(git -C "$T/bystander" symbolic-ref HEAD) $(git -C "$T/bystander" rev-parse HEAD)" = "$was" ] || fail "GIT_DIR: another repository was checked out"
[ -z "$(git -C "$T/bystander" status --porcelain)" ] || fail "GIT_DIR: another repository's index changed"
[ "$(git -C "$T/cfg6/plugins/rex-blocks" rev-parse HEAD)" = "$(g rev-parse v0.2.0)" ] || fail "GIT_DIR: the plugin was not updated"

# Piped into bash (curl | bash style), including --help.
C3="$T/cfg3"; mkdir -p "$C3"
HOME="$T/home" REX_CONFIG_DIR="$C3" REPO_URL="$UP" REF=main NO_BUILD=1 bash < "$ROOT/install.sh" >/dev/null 2>&1 || fail "piped install failed"
[ -d "$C3/plugins/rex-blocks/.git" ] || fail "piped install did not clone"
grep -q NO_BUILD <<<"$(bash -s -- --help < "$ROOT/install.sh")" || fail "piped --help"
echo "INSTALL_SH_OK"
