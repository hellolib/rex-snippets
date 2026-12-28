#!/usr/bin/env bash
# rex-snippets installer.
#
# Usage:
#   ./install.sh [--from-source]
#   curl -fsSL https://github.com/hellolib/rex-snippets/releases/latest/download/install.sh | bash
#
# Environment overrides:
#   REX_CONFIG / XDG_CONFIG_HOME  Rex config directory base
#   REX_SNIPPETS_CODE_DIR         plugin code directory (default <rex config>/rex-snippets)
#   REX_SNIPPETS_DATA_DIR         data directory (default $XDG_DATA_HOME/rex-snippets)
#   REX_SNIPPETS_BIN              binary path (default ~/.local/bin/rex-snippets)
#   REX_SNIPPETS_INIT_LUA         Rex init.lua path
#   REX_SNIPPETS_BIN_SRC          install this local binary instead of building
#   REX_SNIPPETS_REPO             git repository URL (default hellolib/rex-snippets)
#   REX_SNIPPETS_VERSION          release tag (default latest)
#   REX_SNIPPETS_FROM_SOURCE=1    build with cargo
#   REX_SNIPPETS_NO_RELOAD=1      do not run `rex config reload`

set -euo pipefail

FROM_SOURCE="${REX_SNIPPETS_FROM_SOURCE:-0}"
for arg in "$@"; do
  case "$arg" in
    --from-source) FROM_SOURCE=1 ;;
    -h|--help)
      sed -n '2,17p' "$0" | sed 's/^# \{0,1\}//'
      exit 0
      ;;
    *)
      echo "install.sh: unknown argument: $arg" >&2
      exit 2
      ;;
  esac
done

case "$(uname -s 2>/dev/null || echo unknown)" in
  MINGW*|MSYS*|CYGWIN*)
    echo "install.sh: Windows detected, use install.ps1 (powershell -ExecutionPolicy Bypass -File install.ps1)" >&2
    exit 2
    ;;
esac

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
    "$HOME/Library/Application Support/com.superlogical.rex/RexServer/Versions/Current/Rex Server.app/Contents/MacOS/rex" \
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

REPO_SLUG="${REX_SNIPPETS_REPO:-hellolib/rex-snippets}"
VERSION="${REX_SNIPPETS_VERSION:-latest}"
if [ "$VERSION" = "latest" ]; then
  BASE_URL="https://github.com/$REPO_SLUG/releases/latest/download"
else
  BASE_URL="https://github.com/$REPO_SLUG/releases/download/$VERSION"
fi
SCRIPT_DIR=""
if [ -n "${BASH_SOURCE[0]:-}" ] && [ -f "${BASH_SOURCE[0]}" ]; then
  SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
fi
LOCAL_REPO=""
if [ -n "$SCRIPT_DIR" ] && [ -f "$SCRIPT_DIR/lua/init.lua" ] && [ -f "$SCRIPT_DIR/lua/bridge.lua" ]; then
  LOCAL_REPO="$SCRIPT_DIR"
fi
CODE_DIR="${REX_SNIPPETS_CODE_DIR:-$REX_CONFIG_DIR/rex-snippets}"
DATA_DIR="${REX_SNIPPETS_DATA_DIR:-$DATA_HOME/rex-snippets}"
BIN_PATH="${REX_SNIPPETS_BIN:-$HOME_DIR/.local/bin/rex-snippets}"
INIT_LUA="${REX_SNIPPETS_INIT_LUA:-$REX_CONFIG_DIR/init.lua}"

mkdir -p "$(dirname "$BIN_PATH")" "$REX_CONFIG_DIR"

info "install code to $CODE_DIR"
mkdir -p "$CODE_DIR/lua"
if [ -n "$LOCAL_REPO" ]; then
  cp -f "$LOCAL_REPO/lua/init.lua" "$CODE_DIR/lua/init.lua"
  cp -f "$LOCAL_REPO/lua/bridge.lua" "$CODE_DIR/lua/bridge.lua"
else
  case "$VERSION" in
    latest) RAW_REF="main" ;;
    *) RAW_REF="$VERSION" ;;
  esac
  info "download Lua plugin"
  for name in init.lua bridge.lua; do
    if ! curl -fsSL --retry 3 --retry-delay 1 "$BASE_URL/$name" -o "$CODE_DIR/lua/$name"; then
      warn "could not download $BASE_URL/$name; trying repository source"
      RAW_URL="https://raw.githubusercontent.com/$REPO_SLUG/$RAW_REF/lua/$name"
      curl -fsSL --retry 3 --retry-delay 1 "$RAW_URL" -o "$CODE_DIR/lua/$name" || die "failed to download $RAW_URL"
    fi
  done
fi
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
  [ -n "$SCRIPT_DIR" ] || die "--from-source needs install.sh in a repository checkout"
  command -v cargo >/dev/null 2>&1 || die "cargo is required for --from-source"
  info "build release binary with cargo"
  (cd "$SCRIPT_DIR" && cargo build --release --offline)
  install_binary_atomic "$SCRIPT_DIR/target/release/rex-snippets"
else
  OS="$(uname -s)"
  ARCH="$(uname -m)"
  case "$OS" in
    Linux) OS_NAME="linux" ;;
    Darwin) OS_NAME="macos" ;;
    *) die "unsupported OS: $OS" ;;
  esac
  case "$ARCH" in
    x86_64|amd64) ARCH_NAME="x86_64" ;;
    aarch64|arm64) ARCH_NAME="aarch64" ;;
    *) die "unsupported architecture: $ARCH" ;;
  esac
  ASSET="rex-snippets-${OS_NAME}-${ARCH_NAME}"
  TMP_DIR="$(mktemp -d)"
  trap 'rm -rf "$TMP_DIR"' EXIT
  info "download $ASSET"
  if ! curl -fsSL "$BASE_URL/$ASSET" -o "$TMP_DIR/$ASSET"; then
    die "failed to download $BASE_URL/$ASSET (use --from-source to build locally)"
  fi
  if ! curl -fsSL "$BASE_URL/SHA256SUMS" -o "$TMP_DIR/SHA256SUMS"; then
    die "failed to download $BASE_URL/SHA256SUMS; refusing to install an unverified binary"
  fi
  info "verify SHA256SUMS"
  EXPECTED_HASH="$(awk -v asset="$ASSET" '$2 == asset { print tolower($1); exit }' "$TMP_DIR/SHA256SUMS")"
  [ -n "$EXPECTED_HASH" ] || die "SHA256SUMS has no entry for $ASSET"
  if command -v sha256sum >/dev/null 2>&1; then
    ACTUAL_HASH="$(sha256sum "$TMP_DIR/$ASSET" | awk '{ print tolower($1) }')"
  elif command -v shasum >/dev/null 2>&1; then
    ACTUAL_HASH="$(shasum -a 256 "$TMP_DIR/$ASSET" | awk '{ print tolower($1) }')"
  else
    die "sha256sum or shasum is required to verify the release binary"
  fi
  [ "$ACTUAL_HASH" = "$EXPECTED_HASH" ] || die "checksum verification failed for $ASSET"
  chmod 0755 "$TMP_DIR/$ASSET"
  install_binary_atomic "$TMP_DIR/$ASSET"
fi

info "initialize rex-snippets data"
REX_SNIPPETS_DATA_DIR="$DATA_DIR" REX_SNIPPETS_INIT_LUA="$INIT_LUA" \
  "$BIN_PATH" init >/dev/null

# Ensure data file exists.
if [ ! -f "$DATA_DIR/snippets.json" ]; then
  printf '{\n  "version": 1,\n  "snippets": []\n}\n' > "$DATA_DIR/snippets.json"
  chmod 0600 "$DATA_DIR/snippets.json"
fi

if [ "${REX_SNIPPETS_NO_RELOAD:-0}" != "1" ]; then
  if REX_CLI="$(find_rex_cli)"; then
    if "$REX_CLI" config check >/dev/null 2>&1; then
      "$REX_CLI" config reload >/dev/null 2>&1 || warn "could not reload the running Rex server; it will load the config on next start"
    else
      warn "rex config check reported an issue; fix your config before using the plugin"
    fi
  fi
fi

info "installed rex-snippets"
printf '  binary: %s\n  code:   %s\n  data:   %s\n' "$BIN_PATH" "$CODE_DIR" "$DATA_DIR"
