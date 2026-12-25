#!/usr/bin/env bash
# Install or update rex-blocks into Rex's plugin directory and build the sidecar.
# Idempotent: re-running updates the checkout. It never edits init.lua; it prints the snippet.
#   bash install.sh              # latest release tag
#   REF=v0.1.0 bash install.sh   # a specific tag/branch/commit
#   NO_BUILD=1 bash install.sh   # skip the mise build step
# Env: REX_CONFIG_DIR (default ${XDG_CONFIG_HOME:-~/.config}/rex), REPO_URL (default the GitHub repo), REF, NO_BUILD.
set -euo pipefail

main() {
  case "${1:-}" in
    -h|--help)
      cat <<'USAGE'
Install or update rex-blocks into Rex's plugin directory and build the sidecar.
Idempotent: re-running updates the checkout. It never edits init.lua; it prints the snippet.
  bash install.sh              # latest release tag
  REF=v0.1.0 bash install.sh   # a specific tag/branch/commit
  NO_BUILD=1 bash install.sh   # skip the mise build step
Env: REX_CONFIG_DIR (default ${XDG_CONFIG_HOME:-~/.config}/rex), REPO_URL (default the GitHub repo), REF, NO_BUILD.
USAGE
      exit 0 ;;
  esac

  REPO_URL="${REPO_URL:-https://github.com/andrew-bierman/rex-blocks}"
  CONFIG_DIR="${REX_CONFIG_DIR:-${XDG_CONFIG_HOME:-$HOME/.config}/rex}"
  # The printed snippet must work from any directory.
  case "$CONFIG_DIR" in /*) ;; *) CONFIG_DIR="$PWD/$CONFIG_DIR" ;; esac
  PLUGIN_DIR="$CONFIG_DIR/plugins/rex-blocks"

  command -v git >/dev/null || { echo "git is required" >&2; exit 1; }
  [ "$(uname -s)" = "Linux" ] || echo "warning: rex-blocks is documented for Linux hosts only" >&2

  mkdir -p "$CONFIG_DIR/plugins"
  if [ -d "$PLUGIN_DIR/.git" ]; then
    # --force: a re-pointed upstream tag must update, not abort the re-run.
    git -C "$PLUGIN_DIR" fetch -q --tags --force origin
  else
    git -c advice.detachedHead=false clone -q "$REPO_URL" "$PLUGIN_DIR"
  fi

  if [ -z "${REF:-}" ]; then
    REF="$(git -C "$PLUGIN_DIR" -c versionsort.suffix=- tag --list 'v*' --sort=-v:refname | head -n1)"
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
    git -C "$PLUGIN_DIR" -c advice.detachedHead=false checkout -q "$REF"
  fi
  echo "==> installed rex-blocks $REF ($(git -C "$PLUGIN_DIR" rev-parse --short HEAD)) in $PLUGIN_DIR"

  if [ -d "$CONFIG_DIR/plugins/rex-ledger" ]; then
    echo "==> rex-ledger found (enable its shell hook so commands are recorded)"
  else
    echo "warning: rex-ledger is not installed in $CONFIG_DIR/plugins; rex-blocks shows nothing without it" >&2
    echo "         see https://github.com/andrew-bierman/rex-ledger" >&2
  fi

  if [ -n "${NO_BUILD:-}" ]; then
    echo "==> NO_BUILD set; to build the sidecar run: cd $PLUGIN_DIR && mise trust && mise install && mise run install"
  elif command -v mise >/dev/null; then
    echo "==> building rex-blocks with mise (installs to ~/.local/bin)"
    (cd "$PLUGIN_DIR" && mise trust && mise install && mise run install) </dev/null
  else
    echo "warning: mise not found; build the sidecar yourself:" >&2
    echo "         cd $PLUGIN_DIR && mise trust && mise install && mise run install" >&2
  fi

  case ":$PATH:" in
    *":$HOME/.local/bin:"*) ;;
    *) echo "warning: $HOME/.local/bin is not on PATH; add it to run rex-blocks from a shell" >&2 ;;
  esac

  # The snippet must point where this run installed, including REX_CONFIG_DIR.
  case "$PLUGIN_DIR" in
    "$HOME"/*) PLUGIN_SNIPPET_DIR="\" .. os.getenv(\"HOME\") .. \"${PLUGIN_DIR#"$HOME"}" ;;
    *) PLUGIN_SNIPPET_DIR="$PLUGIN_DIR" ;;
  esac
  cat <<LUA

Add this to $CONFIG_DIR/init.lua (this installer does not edit it):

package.path = "$PLUGIN_SNIPPET_DIR/lua/?.lua;" .. package.path
require("rex_blocks").setup{
  binary = os.getenv("HOME") .. "/.local/bin/rex-blocks",
  ledger = "~/.local/share/rex-ledger",
  bind   = "ctrl+b>B",   -- optional
}
LUA

  # Checking the config here would check it before the snippet is added. Print the order instead.
  echo "Next: rex config reload && rex config check"
}

main "$@"
