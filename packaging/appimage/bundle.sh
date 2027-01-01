#!/usr/bin/env bash
# ABOUTME: Fills an AppDir with a libvirt-top binary and all its libraries except glibc.
# ABOUTME: Runs in the image of packaging/Containerfile.build. Usage: bundle.sh BINARY APPDIR

set -euo pipefail

binary="$1"
appdir="$2"

rm -rf "$appdir"
install -D -m 755 "$binary" "$appdir/usr/bin/libvirt-top"
mkdir -p "$appdir/usr/lib"

# glibc must come from the host, because it has to match the dynamic loader of the host.
libraries="$(ldd "$binary" | awk '$2 == "=>" { print $3 }' |
    grep -v -E '/(libc|libm|libdl|libpthread|librt|libresolv|libutil)\.so')"
# shellcheck disable=SC2086  # one path per word, on purpose
cp --dereference --target-directory "$appdir/usr/lib" $libraries
