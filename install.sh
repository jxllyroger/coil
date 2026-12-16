#!/usr/bin/env bash
set -e

COIL_SRC="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
COIL_DEST="$HOME/.local/share/coil"
BIN_DIR="$HOME/.local/bin"
APP_DIR="$HOME/.local/share/applications"
ICON_DIR="$HOME/.local/share/icons/hicolor/scalable/apps"

SKIP_DEPS=0
for arg in "$@"; do
    case "$arg" in
        --no-deps) SKIP_DEPS=1 ;;
        -h|--help)
            echo "Usage: ./install.sh [--no-deps]"
            exit 0 ;;
        *) echo "Unknown option: $arg"; exit 1 ;;
    esac
done

have_deps() {
    python3 -c 'import gi; gi.require_version("Gtk", "3.0"); gi.require_version("Vte", "2.91"); from gi.repository import Gtk, Vte' &>/dev/null
}

echo "=== Coil Installer ==="
if [ "$SKIP_DEPS" -eq 0 ] && ! have_deps; then
    if command -v apt-get &>/dev/null; then
        sudo apt-get update && sudo apt-get install -y python3 python3-gi gir1.2-gtk-3.0 gir1.2-vte-2.91 git
    elif command -v dnf &>/dev/null; then
        sudo dnf install -y python3 python3-gobject gtk3 vte291 git
    elif command -v yum &>/dev/null; then
        sudo yum install -y python3 python3-gobject gtk3 vte291 git
    elif command -v pacman &>/dev/null; then
        sudo pacman -S --needed --noconfirm python python-gobject gtk3 vte3 git
    elif command -v zypper &>/dev/null; then
        sudo zypper --non-interactive install python3 python3-gobject typelib-1_0-Gtk-3_0 typelib-1_0-Vte-2_91 git
    elif command -v apk &>/dev/null; then
        sudo apk add python3 py3-gobject3 gtk+3.0 vte3 git
    elif command -v xbps-install &>/dev/null; then
        sudo xbps-install -Sy python3 python3-gobject gtk+3 vte3 git
    fi
fi

if ! have_deps; then
    echo "Error: Missing Python GTK 3 or VTE 2.91 bindings (e.g. python3-gi gir1.2-gtk-3.0 gir1.2-vte-2.91)."
    exit 1
fi

mkdir -p "$COIL_DEST" "$BIN_DIR" "$APP_DIR" "$ICON_DIR"
cp "$COIL_SRC/coil/assets/coil.svg" "$ICON_DIR/coil.svg"
cp "$COIL_SRC/main.py" "$COIL_SRC/VERSION" "$COIL_DEST/"
rm -rf "$COIL_DEST/coil"
cp -r "$COIL_SRC/coil" "$COIL_DEST/"
find "$COIL_DEST/coil" -name __pycache__ -type d -prune -exec rm -rf {} +

cat > "$BIN_DIR/coil" <<WRAP
#!/bin/sh
if [ "$1" = "--toggle" ]; then exec python3 "$COIL_DEST/main.py" --toggle; fi
nohup python3 "$COIL_DEST/main.py" "$@" >/dev/null 2>&1 &
WRAP
chmod +x "$BIN_DIR/coil"

cat > "$APP_DIR/coil.desktop" <<DESKTOP
[Desktop Entry]
Type=Application
Name=Coil
Comment=Sysadmin Terminal & Playbook Workbench
Exec=python3 $COIL_DEST/main.py
Icon=coil
Terminal=false
Categories=System;TerminalEmulator;
DESKTOP

if [[ ":$PATH:" != *":$BIN_DIR:"* ]] && [ -f "$HOME/.bashrc" ]; then
    grep -qxF 'export PATH="$HOME/.local/bin:$PATH"' "$HOME/.bashrc" || echo 'export PATH="$HOME/.local/bin:$PATH"' >> "$HOME/.bashrc"
    export PATH="$BIN_DIR:$PATH"
fi

echo "Installed Coil! Run 'coil' to launch."
