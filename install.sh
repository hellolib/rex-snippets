#!/usr/bin/env bash
# rex-snippets installer.
#
# Usage:
#   ./install.sh [--from-source]
#
# Environment overrides:
#   REX_CONFIG / XDG_CONFIG_HOME  Rex config directory base
#   REX_SNIPPETS_CODE_DIR         plugin code directory (default <rex config>/rex-snippets)
#   REX_SNIPPETS_DATA_DIR         data directory (default $XDG_DATA_HOME/rex-snippets)
#   REX_SNIPPETS_BIN              binary path (default ~/.local/bin/rex-snippets)
#   REX_SNIPPETS_INIT_LUA         Rex init.lua path
#   REX_SNIPPETS_BIN_SRC          install this local binary instead of building
#   REX_SNIPPETS_FROM_SOURCE=1    build with cargo
#   REX_SNIPPETS_NO_RELOAD=1      do not run `rex config reload`

set -euo pipefail

FROM_SOURCE="${REX_SNIPPETS_FROM_SOURCE:-0}"
for arg in "$@"; do
  case "$arg" in
    --from-source) FROM_SOURCE=1 ;;
    -h|--help)
      sed -n '2,16p' "$0" | sed 's/^# \{0,1\}//'
      exit 0
      ;;
    *)
      echo "install.sh: unknown argument: $arg" >&2
      exit 2
      ;;
  esac
done

info() { printf '==> %s\n' "$*"; }
warn() { printf 'warning: %s\n' "$*" >&2; }
die() { printf 'error: %s\n' "$*" >&2; exit 1; }

find_rex_cli() {
  if command -v rex >/dev/null 2>&1; then
    command -v rex
    return 0
  fi
  local candidate
  for candidate in \
    "$HOME/.local/bin/rex" \
    "/usr/local/bin/rex" \
    "/opt/homebrew/bin/rex"; do
    if [ -x "$candidate" ]; then
      printf '%s\n' "$candidate"
      return 0
    fi
  done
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

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
CODE_DIR="${REX_SNIPPETS_CODE_DIR:-$REX_CONFIG_DIR/rex-snippets}"
DATA_DIR="${REX_SNIPPETS_DATA_DIR:-$DATA_HOME/rex-snippets}"
BIN_PATH="${REX_SNIPPETS_BIN:-$HOME_DIR/.local/bin/rex-snippets}"
INIT_LUA="${REX_SNIPPETS_INIT_LUA:-$REX_CONFIG_DIR/init.lua}"

mkdir -p "$(dirname "$BIN_PATH")" "$REX_CONFIG_DIR"

info "install code to $CODE_DIR"
mkdir -p "$CODE_DIR/lua"
cp -f "$SCRIPT_DIR/lua/init.lua" "$CODE_DIR/lua/init.lua"
cp -f "$SCRIPT_DIR/lua/bridge.lua" "$CODE_DIR/lua/bridge.lua"
cp -f "$CODE_DIR/lua/init.lua" "$CODE_DIR/init.lua"
cp -f "$CODE_DIR/lua/bridge.lua" "$CODE_DIR/bridge.lua"

install_binary_atomic() {
  local src="$1"
  [ -x "$src" ] || die "binary not executable: $src"
  local tmp="${BIN_PATH}.tmp.$$"
  cp "$src" "$tmp"
  chmod 0755 "$tmp"
  mv -f "$tmp" "$BIN_PATH"
}

if [ -n "${REX_SNIPPETS_BIN_SRC:-}" ]; then
  info "install local binary $REX_SNIPPETS_BIN_SRC"
  install_binary_atomic "$REX_SNIPPETS_BIN_SRC"
elif [ "$FROM_SOURCE" = "1" ]; then
  command -v cargo >/dev/null 2>&1 || die "cargo is required for --from-source"
  info "build release binary with cargo"
  (cd "$SCRIPT_DIR" && cargo build --release --offline)
  install_binary_atomic "$SCRIPT_DIR/target/release/rex-snippets"
else
  die "pass --from-source (build locally) or set REX_SNIPPETS_BIN_SRC"
fi

info "initialize rex-snippets data"
REX_SNIPPETS_DATA_DIR="$DATA_DIR" REX_SNIPPETS_INIT_LUA="$INIT_LUA" \
  "$BIN_PATH" init >/dev/null

# Ensure data file exists.
if [ ! -f "$DATA_DIR/snippets.json" ]; then
  printf '{\n  "version": 1,\n  "snippets": []\n}\n' > "$DATA_DIR/snippets.json"
  chmod 0600 "$DATA_DIR/snippets.json"
fi

info "install managed load block in $INIT_LUA"
INIT_LUA="$INIT_LUA" python3 - <<'PY'
import os
from pathlib import Path

path = Path(os.path.expanduser(os.environ["INIT_LUA"]))
start = "-- >>> rex-snippets managed load >>>"
end = "-- <<< rex-snippets managed load <<<"
block = f"{start}\nrequire(\"rex-snippets\").setup{{}}\n{end}\n"
if path.exists():
    text = path.read_text()
    mode = path.stat().st_mode & 0o777
else:
    text = ""
    mode = 0o644
lines = text.splitlines(keepends=True)
out = []
skip = False
for line in lines:
    s = line.strip()
    if s == start:
        skip = True
        continue
    if s == end:
        skip = False
        continue
    if not skip:
        out.append(line)
new = "".join(out)
if new and not new.endswith("\n"):
    new += "\n"
new += block
path.write_text(new)
os.chmod(path, mode)
PY

if [ "${REX_SNIPPETS_NO_RELOAD:-0}" != "1" ]; then
  if REX_CLI="$(find_rex_cli)"; then
    "$REX_CLI" config reload >/dev/null 2>&1 || warn "rex config reload failed"
  fi
fi

info "installed rex-snippets"
printf '  binary: %s\n  code:   %s\n  data:   %s\n' "$BIN_PATH" "$CODE_DIR" "$DATA_DIR"
