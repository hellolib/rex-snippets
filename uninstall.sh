#!/usr/bin/env bash
# rex-snippets uninstaller.
#
# Usage:
#   ./uninstall.sh           remove plugin code/binary and init.lua marker; keep data
#   ./uninstall.sh --purge   also remove the data directory

set -euo pipefail

PURGE=0
for arg in "$@"; do
  case "$arg" in
    --purge) PURGE=1 ;;
    -h|--help)
      sed -n '2,9p' "$0" | sed 's/^# \{0,1\}//'
      exit 0
      ;;
    *)
      echo "uninstall.sh: unknown argument: $arg" >&2
      exit 2
      ;;
  esac
done

info() { printf '==> %s\n' "$*"; }

find_rex_cli() {
  if command -v rex >/dev/null 2>&1; then
    command -v rex
    return 0
  fi
  if [ -x "$HOME/.local/bin/rex" ]; then
    printf '%s\n' "$HOME/.local/bin/rex"
    return 0
  fi
  return 1
}

HOME_DIR="${HOME:?HOME is not set}"
CONFIG_HOME="${XDG_CONFIG_HOME:-$HOME_DIR/.config}"
DATA_HOME="${XDG_DATA_HOME:-$HOME_DIR/.local/share}"
if [ -n "${REX_CONFIG:-}" ]; then
  case "$REX_CONFIG" in
    *.lua) REX_CONFIG_DIR="$(dirname "$REX_CONFIG")" ;;
    *) REX_CONFIG_DIR="$REX_CONFIG" ;;
  esac
else
  REX_CONFIG_DIR="$CONFIG_HOME/rex"
fi
CODE_DIR="${REX_SNIPPETS_CODE_DIR:-$REX_CONFIG_DIR/rex-snippets}"
DATA_DIR="${REX_SNIPPETS_DATA_DIR:-$DATA_HOME/rex-snippets}"
BIN_PATH="${REX_SNIPPETS_BIN:-$HOME_DIR/.local/bin/rex-snippets}"
INIT_LUA="${REX_SNIPPETS_INIT_LUA:-$REX_CONFIG_DIR/init.lua}"

if [ -x "$BIN_PATH" ]; then
  if [ "$PURGE" = "1" ]; then
    REX_SNIPPETS_DATA_DIR="$DATA_DIR" REX_SNIPPETS_INIT_LUA="$INIT_LUA" "$BIN_PATH" uninit --purge
  else
    REX_SNIPPETS_DATA_DIR="$DATA_DIR" REX_SNIPPETS_INIT_LUA="$INIT_LUA" "$BIN_PATH" uninit
  fi
fi

rm -rf "$CODE_DIR"
rm -f "$BIN_PATH" "${BIN_PATH}.tmp."*

if [ "${REX_SNIPPETS_NO_RELOAD:-0}" != "1" ]; then
  if REX_CLI="$(find_rex_cli)"; then
    "$REX_CLI" config reload >/dev/null 2>&1 || true
  fi
fi

info "rex-snippets removed"
