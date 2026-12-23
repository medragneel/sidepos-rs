#!/usr/bin/env sh
# Installs sidePos for the current user (no root needed): binary, icon and menu entry.
# Usage: ./install.sh [path/to/sidepos-binary]   (default: ../target/release/sidepos)
set -eu
here="$(cd "$(dirname "$0")" && pwd)"
bin="${1:-$here/../target/release/sidepos}"
[ -x "$bin" ] || { echo "Binary not found: $bin (build with: cargo build --release -p sidepos-app)"; exit 1; }
prefix="${PREFIX:-$HOME/.local}"
install -Dm755 "$bin" "$prefix/bin/sidepos"
install -Dm644 "$here/sidepos-256.png" "$prefix/share/icons/hicolor/256x256/apps/sidepos.png"
install -Dm644 "$here/sidepos.svg" "$prefix/share/icons/hicolor/scalable/apps/sidepos.svg"
install -Dm644 "$here/sidepos.desktop" "$prefix/share/applications/sidepos.desktop"
command -v update-desktop-database >/dev/null 2>&1 && update-desktop-database "$prefix/share/applications" 2>/dev/null || true
echo "Installed to $prefix. Make sure $prefix/bin is in your PATH, then run: sidepos"
echo "Your business data stays where it is (not touched by install or uninstall)."
