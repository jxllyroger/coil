#!/usr/bin/env bash
set -e

COIL_SRC="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
COIL_DEST="$HOME/.local/share/coil"
BIN_DIR="$HOME/.local/bin"
APP_DIR="$HOME/.local/share/applications"

echo "=== Coil Installer ==="
if [[ "$1" != "--no-deps" ]]; then
    if command -v apt-get &>/dev/null; then
        sudo apt-get update && sudo apt-get install -y python3 python3-gi gir1.2-gtk-3.0 gir1.2-vte-2.91 git
    elif command -v dnf &>/dev/null; then
        sudo dnf install -y python3 python3-gobject gtk3 vte291 git
    elif command -v pacman &>/dev/null; then
        sudo pacman -S --needed --noconfirm python python-gobject gtk3 vte3 git
    fi
fi

mkdir -p "$COIL_DEST" "$BIN_DIR" "$APP_DIR"
cp "$COIL_SRC/main.py" "$COIL_SRC/VERSION" "$COIL_DEST/"
rm -rf "$COIL_DEST/coil"
cp -r "$COIL_SRC/coil" "$COIL_DEST/"
find "$COIL_DEST/coil" -name __pycache__ -type d -prune -exec rm -rf {} +

cat > "$BIN_DIR/coil" <<WRAP
#!/bin/sh
nohup python3 "$COIL_DEST/main.py" >/dev/null 2>&1 &
WRAP
chmod +x "$BIN_DIR/coil"

cat > "$APP_DIR/coil.desktop" <<DESKTOP
[Desktop Entry]
Type=Application
Name=Coil
Comment=Sysadmin Terminal & Playbook Workbench
Exec=python3 $COIL_DEST/main.py
Icon=utilities-terminal
Terminal=false
Categories=System;TerminalEmulator;
DESKTOP

echo "Installed Coil! Run 'coil' to launch."
