#!/usr/bin/env sh
# Removes the program files. Your business data (sidepos.db and backups/) is NOT deleted.
set -eu
prefix="${PREFIX:-$HOME/.local}"
rm -f "$prefix/bin/sidepos" "$prefix/share/applications/sidepos.desktop" \
      "$prefix/share/icons/hicolor/256x256/apps/sidepos.png" "$prefix/share/icons/hicolor/scalable/apps/sidepos.svg"
echo "sidePos removed. Data folder left untouched."
