#!/usr/bin/env bash
# Install or update rex-blocks into Rex's plugin directory and build the sidecar.
# Idempotent: re-running updates the checkout. It never edits init.lua; it prints the snippet.
#   bash install.sh              # latest release tag
#   REF=v0.1.0 bash install.sh   # a specific tag/branch/commit
#   NO_BUILD=1 bash install.sh   # skip the build step (mise, else cargo)
# Env: REX_CONFIG_DIR (default ${XDG_CONFIG_HOME:-~/.config}/rex), REPO_URL (default the GitHub repo), REF, NO_BUILD.
set -euo pipefail

# $1 as the inside of a double-quoted Lua string.
lua_escape() {
  local s="$1" bs='\' q='"'
  s="${s//"$bs"/"$bs$bs"}"
  printf '%s' "${s//"$q"/"$bs$q"}"
}

# The Lua side and the binary must match, so an upgrade that cannot build goes back.
build_failed() {
  if [ -n "$PREV" ] && git -C "$PLUGIN_DIR" -c advice.detachedHead=false checkout -q "$PREV"; then
    echo "build failed or was interrupted; restored the previous checkout ($PREV)" >&2
  else
    echo "build failed or was interrupted; the sidecar is not installed" >&2
  fi
  exit 1
}

main() {
  case "${1:-}" in
    -h|--help)
      cat <<'USAGE'
Install or update rex-blocks into Rex's plugin directory and build the sidecar.
Idempotent: re-running updates the checkout. It never edits init.lua; it prints the snippet.
  bash install.sh              # latest release tag
  REF=v0.1.0 bash install.sh   # a specific tag/branch/commit
  NO_BUILD=1 bash install.sh   # skip the build step (mise, else cargo)
Env: REX_CONFIG_DIR (default ${XDG_CONFIG_HOME:-~/.config}/rex), REPO_URL (default the GitHub repo), REF, NO_BUILD.
USAGE
      exit 0 ;;
  esac

  URL_GIVEN="${REPO_URL:-}"
  REPO_URL="${REPO_URL:-https://github.com/andrew-bierman/rex-blocks}"
  CONFIG_DIR="${REX_CONFIG_DIR:-${XDG_CONFIG_HOME:-$HOME/.config}/rex}"
  # The printed snippet must work from any directory.
  case "$CONFIG_DIR" in /*) ;; *) CONFIG_DIR="$PWD/$CONFIG_DIR" ;; esac
  PLUGIN_DIR="$CONFIG_DIR/plugins/rex-blocks"

  command -v git >/dev/null || { echo "git is required" >&2; exit 1; }
  # Set in a git hook, these win over `git -C`: the checkout below would hit that repository.
  unset GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE GIT_COMMON_DIR GIT_OBJECT_DIRECTORY \
    GIT_ALTERNATE_OBJECT_DIRECTORIES GIT_NAMESPACE GIT_PREFIX
  [ "$(uname -s)" = "Linux" ] || echo "warning: rex-blocks is documented for Linux hosts only" >&2

  if [ -L "$PLUGIN_DIR" ]; then
    echo "$PLUGIN_DIR is a symlink; not touching the checkout it points to. Update that yourself, or remove the link." >&2
    exit 1
  fi
  mkdir -p "$CONFIG_DIR/plugins"
  PREV=""
  if [ -d "$PLUGIN_DIR/.git" ]; then
    PREV="$(git -C "$PLUGIN_DIR" symbolic-ref --short -q HEAD || git -C "$PLUGIN_DIR" rev-parse -q --verify HEAD || true)"
    [ -z "$URL_GIVEN" ] || git -C "$PLUGIN_DIR" remote set-url origin "$REPO_URL"
    # --force: a re-pointed upstream tag must update, not abort the re-run.
    # --prune: a deleted branch `foo` must not block a new `foo/bar`.
    git -C "$PLUGIN_DIR" fetch -q --prune --tags --force origin
  else
    git -c advice.detachedHead=false clone -q "$REPO_URL" "$PLUGIN_DIR"
  fi

  if [ -z "${REF:-}" ]; then
    # Ask the remote: a tag withdrawn there can still exist in this checkout.
    # Prereleases (v1.2.3-rc.1) are installed only when nothing else was released.
    TAGS="$(git -C "$PLUGIN_DIR" -c versionsort.suffix=- ls-remote --tags --refs --sort=-v:refname origin 'refs/tags/v*' | sed 's#^.*refs/tags/##')"
    REF="$(sed -n '/-/!{p;q;}' <<<"$TAGS")"
    [ -n "$REF" ] || REF="$(sed -n 1p <<<"$TAGS")"
    # The published v0.2.0 points to Cargo 0.1.0. Use the CI-verified
    # replacement only for that exact tag, preserving explicit rollback.
    if [ "$REF" = v0.2.0 ] &&
       [ "$(git -C "$PLUGIN_DIR" rev-parse 'refs/tags/v0.2.0^{commit}')" = c4584d94c96bd519d8f4619d42a8737094b4b7c3 ]; then
      REF=a7a9bb2ccb8e4044b0db54d5be6b8411267826e4
    fi
  fi
  [ -n "$REF" ] || REF="$(git -C "$PLUGIN_DIR" symbolic-ref --short -q refs/remotes/origin/HEAD | sed 's#^origin/##' || true)"
  [ -n "$REF" ] || { echo "could not determine a ref to install; set REF=..." >&2; exit 1; }
  if git -C "$PLUGIN_DIR" show-ref -q --verify "refs/remotes/origin/$REF"; then
    git -C "$PLUGIN_DIR" -c advice.detachedHead=false checkout -q "origin/$REF"
  else
    # --detach: a REF that only names a file would otherwise "check out" that path and succeed.
    git -C "$PLUGIN_DIR" -c advice.detachedHead=false checkout -q --detach "$REF"
  fi
  echo "==> installed rex-blocks $REF ($(git -C "$PLUGIN_DIR" rev-parse --short HEAD)) in $PLUGIN_DIR"

  if [ -d "$CONFIG_DIR/plugins/rex-ledger" ]; then
    echo "==> rex-ledger found (enable its shell hook so commands are recorded)"
  else
    echo "warning: rex-ledger is not installed in $CONFIG_DIR/plugins; rex-blocks shows nothing without it" >&2
    echo "         see https://github.com/andrew-bierman/rex-ledger" >&2
  fi

  # Ctrl+C must reach build_failed too. The build itself still gets the signal and stops;
  # one that finished anyway installed the binary, so the new checkout is right.
  trap : INT TERM HUP
  HOW="cd $(printf %q "$PLUGIN_DIR") && mise trust && mise install rust && PREFIX=\"\$HOME/.local\" mise run install"
  if [ -n "${NO_BUILD:-}" ]; then
    echo "==> NO_BUILD set; to build the sidecar run: $HOW"
  elif command -v mise >/dev/null; then
    echo "==> building rex-blocks with mise (installs to ~/.local/bin)"
    # Only rust: a bare `mise install` also installs every tool in the user's own mise config.
    (cd "$PLUGIN_DIR" && mise trust && mise install rust && PREFIX="$HOME/.local" mise run install) </dev/null || build_failed
  elif command -v cargo >/dev/null; then
    echo "==> building rex-blocks with cargo (installs to ~/.local/bin)"
    (cd "$PLUGIN_DIR" && cargo install --path . --locked --root "$HOME/.local") </dev/null || build_failed
  else
    echo "warning: neither mise nor cargo found; install one, then build the sidecar yourself:" >&2
    echo "         $HOW" >&2
  fi

  trap - INT TERM HUP

  case ":$PATH:" in
    *":$HOME/.local/bin:"*) ;;
    *) echo "warning: $HOME/.local/bin is not on PATH; add it to run rex-blocks from a shell" >&2 ;;
  esac

  # The snippet must point where this run installed, including REX_CONFIG_DIR.
  case "$PLUGIN_DIR" in
    "$HOME"/*) PLUGIN_SNIPPET_DIR="\" .. os.getenv(\"HOME\") .. \"$(lua_escape "${PLUGIN_DIR#"$HOME"}")" ;;
    *) PLUGIN_SNIPPET_DIR="$(lua_escape "$PLUGIN_DIR")" ;;
  esac
  # Where the hook writes, by the same rule as the hook.
  LEDGER='~/.local/share/rex-ledger'
  [ -z "${XDG_DATA_HOME:-}" ] || LEDGER="$XDG_DATA_HOME/rex-ledger"
  [ -z "${REX_LEDGER_DIR:-}" ] || LEDGER="$REX_LEDGER_DIR"
  cat <<LUA

Add this to $CONFIG_DIR/init.lua (this installer does not edit it):

package.path = "$PLUGIN_SNIPPET_DIR/lua/?.lua;" .. package.path
require("rex_blocks").setup{
  binary = os.getenv("HOME") .. "/.local/bin/rex-blocks",
  ledger = "$(lua_escape "$LEDGER")",
  bind   = "ctrl+b>B",   -- optional
}
LUA

  # Checking the config here would check it before the snippet is added. Print the order instead.
  echo "Next: rex config reload && rex config check"
}

main "$@"
