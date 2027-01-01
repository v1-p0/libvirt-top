#!/usr/bin/env bash
# ABOUTME: Matches the rustup-init checksums in packaging/Containerfile.build to its
# ABOUTME: RUSTUP_VERSION, from the sums rust-lang publishes beside each rustup-init.

# Renovate bumps RUSTUP_VERSION but cannot rewrite the checksums beside it;
# pin-checksums.yml runs this on Renovate's branch to finish the bump.
#
# Usage: update-rustup-sha.sh [CONTAINERFILE]
# RUSTUP_ARCHIVE_URL overrides where the sums are read from (the tests serve
# them from a file:// directory).

set -euo pipefail

ARCHES=(x86_64 aarch64)

file="${1:-packaging/Containerfile.build}"
archive="${RUSTUP_ARCHIVE_URL:-https://static.rust-lang.org/rustup/archive}"

# The version comes from a branch anyone who can push to renovate/** writes,
# and goes into a URL, so only plain dotted numbers are accepted.
version="$(sed -n 's/^ARG RUSTUP_VERSION=//p' "$file")"
if [[ ! "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
    echo "RUSTUP_VERSION in $file is not a plain x.y.z version: '$version'" >&2
    exit 1
fi

# Every sum is fetched and checked before the file is touched, so a failure
# leaves it as it was.
declare -A sums
for arch in "${ARCHES[@]}"; do
    if ! grep -qE "^ +$arch\) sum=[0-9a-f]{64} ;;" "$file"; then
        echo "$file has no checksum line for $arch" >&2
        exit 1
    fi
    url="$archive/$version/$arch-unknown-linux-gnu/rustup-init.sha256"
    if ! published="$(curl -sSfL "$url")"; then
        echo "no checksum published for rustup $version on $arch at $url" >&2
        exit 1
    fi
    sum="${published%% *}"
    if [[ ! "$sum" =~ ^[0-9a-f]{64}$ ]]; then
        echo "the checksum published for rustup $version on $arch is not 64 hex characters" >&2
        exit 1
    fi
    sums[$arch]="$sum"
done

for arch in "${ARCHES[@]}"; do
    sed -i -E "s/^( +$arch\) sum=)[0-9a-f]{64}( ;;)/\1${sums[$arch]}\2/" "$file"
done
echo "rustup $version: ${ARCHES[0]} ${sums[${ARCHES[0]}]}, ${ARCHES[1]} ${sums[${ARCHES[1]}]}"
