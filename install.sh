#!/usr/bin/env bash
set -e

COIL_SRC="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
BIN_DIR="$HOME/.local/bin"
APP_DIR="$HOME/.local/share/applications"
ICON_DIR="$HOME/.local/share/icons/hicolor/scalable/apps"

echo "=== Coil Installer (Rust) ==="

if ! command -v cargo &>/dev/null; then
    echo "Installing Rust toolchain..."
    curl --proto '=https' --tlsv1.2 -sSf https://rustup.rs | sh -s -- -y
    source "$HOME/.cargo/env"
fi

if ! pkg-config --exists gtk+-3.0 vte-2.91 2>/dev/null; then
    if command -v apt-get &>/dev/null; then
        sudo apt-get update && sudo apt-get install -y build-essential pkg-config libgtk-3-dev libvte-2.91-dev
    elif command -v dnf &>/dev/null; then
        sudo dnf install -y gcc pkg-config gtk3-devel vte291-devel
    elif command -v pacman &>/dev/null; then
        sudo pacman -S --needed --noconfirm base-devel pkgconf gtk3 vte3
    fi
fi

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$HOME/.cache/coil-target}"
cargo build --release --manifest-path "$COIL_SRC/Cargo.toml"

mkdir -p "$BIN_DIR" "$APP_DIR" "$ICON_DIR"
cp "$CARGO_TARGET_DIR/release/coil" "$BIN_DIR/coil"
chmod +x "$BIN_DIR/coil"
cp "$COIL_SRC/assets/coil.svg" "$ICON_DIR/coil.svg"

cat > "$APP_DIR/coil.desktop" <<DESKTOP
[Desktop Entry]
Type=Application
Name=Coil
Comment=Sysadmin Terminal & Playbook Workbench
Exec=$BIN_DIR/coil
Icon=coil
Terminal=false
Categories=System;TerminalEmulator;
DESKTOP

# Clean up legacy Python installation files (preserves ~/.config/coil)
rm -rf "$HOME/.local/share/coil"

if [[ ":$PATH:" != *":$BIN_DIR:"* ]] && [ -f "$HOME/.bashrc" ]; then
    grep -qxF 'export PATH="$HOME/.local/bin:$PATH"' "$HOME/.bashrc" || echo 'export PATH="$HOME/.local/bin:$PATH"' >> "$HOME/.bashrc"
fi

echo "Installed Coil! Run 'coil' to launch."
