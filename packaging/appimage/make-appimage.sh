#!/usr/bin/env bash
# ABOUTME: Packs a directory as an AppImage: the runtime, then a squashfs of the directory.
# ABOUTME: Runs in the image of packaging/Containerfile.appimage. Usage: make-appimage APPDIR OUTPUT

set -euo pipefail

appdir="$1"
output="$2"

squashfs="$(mktemp -d)/squashfs"
mksquashfs "$appdir" "$squashfs" -comp zstd -root-owned -noappend -no-progress -quiet
cat /runtime "$squashfs" >"$output"
chmod 755 "$output"
