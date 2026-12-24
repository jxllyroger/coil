#!/usr/bin/env bash
set -e

COIL_SRC="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
BIN_DIR="$HOME/.local/bin"
APP_DIR="$HOME/.local/share/applications"
ICON_DIR="$HOME/.local/share/icons/hicolor/scalable/apps"

echo "=== Coil Installer (Portable Pure-Rust) ==="

if ! command -v cargo &>/dev/null; then
    echo "Installing Rust toolchain..."
    curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y
    source "$HOME/.cargo/env"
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
Comment=Portable Sysadmin Terminal & Playbook Workbench
Exec=$BIN_DIR/coil
Icon=coil
Terminal=false
Categories=System;TerminalEmulator;
DESKTOP

# rm -rf "$HOME/.local/share/coil"   # disabled: deleted data without warning

if [[ ":$PATH:" != *":$BIN_DIR:"* ]] && [ -f "$HOME/.bashrc" ]; then
    grep -qxF 'export PATH="$HOME/.local/bin:$PATH"' "$HOME/.bashrc" || echo 'export PATH="$HOME/.local/bin:$PATH"' >> "$HOME/.bashrc"
fi

echo "Installed Coil! Run 'coil' to launch."
