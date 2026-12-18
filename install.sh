#!/bin/sh
# Build Nocturne and install it for the current user (no root needed):
#   ~/.local/bin/nocturne
#   ~/.local/share/applications/nocturne.desktop  (shows up in your launcher)
set -eu
cd "$(dirname "$0")"
cargo build --release
install -Dm755 target/release/nocturne "$HOME/.local/bin/nocturne"
install -Dm644 assets/nocturne.desktop "$HOME/.local/share/applications/nocturne.desktop"
# Absolute path, so launchers work even without ~/.local/bin in PATH.
sed -i "s|^Exec=.*|Exec=$HOME/.local/bin/nocturne|" "$HOME/.local/share/applications/nocturne.desktop"
command -v update-desktop-database >/dev/null && update-desktop-database "$HOME/.local/share/applications" || true
echo "Installed. Launch \"Nocturne\" from your app launcher."
