#!/usr/bin/env bash
# Installs the locally built Silos binary for the current user on Linux:
# copies it into a portable folder (its `data/` dir lives next to it) and
# registers a Start-menu entry (freedesktop .desktop file + hicolor icons).
# No root needed; nothing is written outside $HOME.
#
#   scripts/install-linux.sh              install/update into ~/Applications/Silos
#   scripts/install-linux.sh <dir>        install/update into <dir>
#   scripts/install-linux.sh --uninstall  remove menu entry and icons (keeps the
#                                         install folder and its data/)
#
# Build first with: npm run tauri build

set -euo pipefail

APP_ID="silos"
REPO_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
BUILT_BIN="$REPO_DIR/src-tauri/target/release/silos"
ICON_SRC="$REPO_DIR/src-tauri/icons"
DATA_HOME="${XDG_DATA_HOME:-$HOME/.local/share}"
DESKTOP_FILE="$DATA_HOME/applications/$APP_ID.desktop"
ICON_ROOT="$DATA_HOME/icons/hicolor"

# size-dir => source file in src-tauri/icons
ICONS=(
  "32x32:32x32.png"
  "64x64:64x64.png"
  "128x128:128x128.png"
  "256x256:128x128@2x.png"
  "512x512:icon.png"
)

refresh_caches() {
  # KDE Plasma (6 / 5), then generic freedesktop caches; all optional.
  if command -v kbuildsycoca6 >/dev/null 2>&1; then
    kbuildsycoca6 >/dev/null 2>&1 || true
  elif command -v kbuildsycoca5 >/dev/null 2>&1; then
    kbuildsycoca5 >/dev/null 2>&1 || true
  fi
  command -v update-desktop-database >/dev/null 2>&1 \
    && update-desktop-database "$DATA_HOME/applications" >/dev/null 2>&1 || true
  command -v gtk-update-icon-cache >/dev/null 2>&1 \
    && gtk-update-icon-cache -q -t "$ICON_ROOT" >/dev/null 2>&1 || true
}

uninstall() {
  rm -f "$DESKTOP_FILE"
  for entry in "${ICONS[@]}"; do
    rm -f "$ICON_ROOT/${entry%%:*}/apps/$APP_ID.png"
  done
  refresh_caches
  echo "Removed Start-menu entry and icons."
  echo "The install folder (and its data/) was left untouched; delete it manually if you want."
}

if [[ "${1:-}" == "--uninstall" ]]; then
  uninstall
  exit 0
fi

INSTALL_DIR="${1:-$HOME/Applications/Silos}"
INSTALL_DIR="$(mkdir -p "$INSTALL_DIR" && cd "$INSTALL_DIR" && pwd)"
TARGET_BIN="$INSTALL_DIR/silos"

if [[ ! -x "$BUILT_BIN" ]]; then
  echo "Binary not found: $BUILT_BIN" >&2
  echo "Build it first with: npm run tauri build" >&2
  exit 1
fi

# Copy then rename, so updating works even while Silos is running
# (overwriting a running executable in place fails with "Text file busy").
cp "$BUILT_BIN" "$TARGET_BIN.new"
chmod 755 "$TARGET_BIN.new"
mv -f "$TARGET_BIN.new" "$TARGET_BIN"

for entry in "${ICONS[@]}"; do
  size="${entry%%:*}"
  src="${entry#*:}"
  install -Dm644 "$ICON_SRC/$src" "$ICON_ROOT/$size/apps/$APP_ID.png"
done

# Desktop Entry Exec= quoting: wrap in double quotes, escape \ " ` $
exec_path=$(printf '%s' "$TARGET_BIN" | sed -e 's/[\\"`$]/\\&/g')

mkdir -p "$(dirname "$DESKTOP_FILE")"
cat > "$DESKTOP_FILE" <<EOF
[Desktop Entry]
Type=Application
Version=1.0
Name=Silos
GenericName=Web App Manager
Comment=Create and manage desktop apps from websites
Exec="$exec_path"
Path=$INSTALL_DIR
Icon=$APP_ID
Terminal=false
Categories=Network;
StartupNotify=true
EOF
# No StartupWMClass here on purpose: KWin reports every Silos window's
# resource name as the executable name ("silos"), and Plasma's task manager
# matches that against StartupWMClass before anything else — so
# StartupWMClass=silos would pull every webapp window onto this entry,
# overriding their own silos-<id>.desktop launchers. The dashboard still
# maps here through its app_id ("silos") matching this file's name.

refresh_caches

echo "Installed Silos to $TARGET_BIN"
echo "Start-menu entry: $DESKTOP_FILE"
echo "App data will be stored in $INSTALL_DIR/data"
