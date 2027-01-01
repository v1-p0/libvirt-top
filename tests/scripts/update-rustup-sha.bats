#!/usr/bin/env bats
# ABOUTME: Tests scripts/update-rustup-sha.sh, which matches the rustup-init checksums in
# ABOUTME: packaging/Containerfile.build to its RUSTUP_VERSION from rust-lang's published sums.

# Most tests serve the archive from a local directory through a file:// URL,
# laid out like static.rust-lang.org/rustup/archive. The last one reads the
# real archive.

OLD_X86="5be191e8c70a5007074254cb74d78dbfdd25cd5a61c27de7b8e5410122ec24f4"
OLD_ARM="a9c168dbea81a84671c6b7a5c1795cb0eb699020110d107ddfca427bd797e697"
NEW_X86="1111111111111111111111111111111111111111111111111111111111111111"
NEW_ARM="2222222222222222222222222222222222222222222222222222222222222222"

setup() {
    ROOT="$(cd "$BATS_TEST_DIRNAME/../.." && pwd)"
    SCRIPT="$ROOT/scripts/update-rustup-sha.sh"
    FILE="$BATS_TEST_TMPDIR/Containerfile"
    ARCHIVE="$BATS_TEST_TMPDIR/archive"
    cp "$ROOT/packaging/Containerfile.build" "$FILE"
}

# Publish a sum for one architecture of a version, in rust-lang's format.
publish() {
    local version="$1" arch="$2" sum="$3"
    mkdir -p "$ARCHIVE/$version/$arch-unknown-linux-gnu"
    echo "$sum *./rustup-init" >"$ARCHIVE/$version/$arch-unknown-linux-gnu/rustup-init.sha256"
}

set_version() {
    sed -i "s|^ARG RUSTUP_VERSION=.*|ARG RUSTUP_VERSION=$1|" "$FILE"
}

update() {
    RUSTUP_ARCHIVE_URL="file://$ARCHIVE" "$SCRIPT" "$FILE"
}

@test "rewrites both checksums to the ones published for the pinned version" {
    set_version 9.9.9
    publish 9.9.9 x86_64 "$NEW_X86"
    publish 9.9.9 aarch64 "$NEW_ARM"

    run update

    [ "$status" -eq 0 ]
    grep -q "x86_64) sum=$NEW_X86 ;;" "$FILE"
    grep -q "aarch64) sum=$NEW_ARM ;;" "$FILE"
}

@test "changes nothing but the two checksums" {
    set_version 9.9.9
    publish 9.9.9 x86_64 "$NEW_X86"
    publish 9.9.9 aarch64 "$NEW_ARM"
    cp "$FILE" "$BATS_TEST_TMPDIR/before"

    run update

    [ "$status" -eq 0 ]
    run diff "$BATS_TEST_TMPDIR/before" "$FILE"
    [ "$(grep -c '^[<>]' <<<"$output")" -eq 4 ]
    [ "$(grep -c "^< .*sum=\($OLD_X86\|$OLD_ARM\)" <<<"$output")" -eq 2 ]
    [ "$(grep -c "^> .*sum=\($NEW_X86\|$NEW_ARM\)" <<<"$output")" -eq 2 ]
}

@test "refuses a version that is not plain dotted numbers, before fetching anything" {
    set_version '1.2.3/../../evil'

    run update

    [ "$status" -eq 1 ]
    [[ "$output" == *"RUSTUP_VERSION"* ]]
    grep -q "sum=$OLD_X86" "$FILE"
}

@test "refuses a published checksum that is not 64 hex characters" {
    set_version 9.9.9
    publish 9.9.9 x86_64 "not-a-checksum"
    publish 9.9.9 aarch64 "$NEW_ARM"

    run update

    [ "$status" -eq 1 ]
    [[ "$output" == *"x86_64"* ]]
    grep -q "sum=$OLD_X86" "$FILE"
    grep -q "sum=$OLD_ARM" "$FILE"
}

@test "fails when the version has no published checksum" {
    set_version 9.9.9

    run update

    [ "$status" -eq 1 ]
    [[ "$output" == *"9.9.9"* ]]
    grep -q "sum=$OLD_X86" "$FILE"
}

@test "fails when the file has no checksum line for an architecture" {
    set_version 9.9.9
    publish 9.9.9 x86_64 "$NEW_X86"
    publish 9.9.9 aarch64 "$NEW_ARM"
    sed -i '/aarch64) sum=/d' "$FILE"

    run update

    [ "$status" -eq 1 ]
    [[ "$output" == *"aarch64"* ]]
    grep -q "sum=$OLD_X86" "$FILE"
}

@test "defaults to packaging/Containerfile.build in the current directory" {
    set_version 9.9.9
    publish 9.9.9 x86_64 "$NEW_X86"
    publish 9.9.9 aarch64 "$NEW_ARM"
    mkdir -p "$BATS_TEST_TMPDIR/repo/packaging"
    mv "$FILE" "$BATS_TEST_TMPDIR/repo/packaging/Containerfile.build"

    cd "$BATS_TEST_TMPDIR/repo"
    run env RUSTUP_ARCHIVE_URL="file://$ARCHIVE" "$SCRIPT"

    [ "$status" -eq 0 ]
    grep -q "x86_64) sum=$NEW_X86 ;;" packaging/Containerfile.build
}

# End to end, against static.rust-lang.org: the committed pins are what
# rust-lang publishes for the committed version, so a run changes nothing.
@test "the committed checksums match the published ones" {
    run "$SCRIPT" "$FILE"

    [ "$status" -eq 0 ]
    cmp "$ROOT/packaging/Containerfile.build" "$FILE"
}
