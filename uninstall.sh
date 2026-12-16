#!/usr/bin/env bash
set -e

REMOVE_CONFIG=0
if [[ "$1" == "--remove-config" ]]; then
    REMOVE_CONFIG=1
fi

echo "=== Coil Uninstaller ==="
pkill -f "$HOME/.local/share/coil/main.py" 2>/dev/null || true

rm -f "$HOME/.local/bin/coil"
rm -f "$HOME/.local/share/applications/coil.desktop"
rm -rf "$HOME/.local/share/coil"

if [[ "$REMOVE_CONFIG" -eq 1 ]]; then
    rm -rf "$HOME/.config/coil"
    echo "Removed Coil app and ~/.config/coil."
else
    echo "Removed Coil app (preserved ~/.config/coil; pass --remove-config to delete it)."
fi
