#!/usr/bin/env bats
# ABOUTME: Tests scripts/sbom.sh, which lists the crates of the release binary as a CycloneDX SBOM.
# ABOUTME: It runs the script on the real Cargo.lock.

setup_file() {
    ROOT="$(cd "$BATS_TEST_DIRNAME/../.." && pwd)"
    export ROOT
    "$ROOT/scripts/sbom.sh" >"$BATS_FILE_TMPDIR/sbom.json"
}

@test "the SBOM names the project and its version" {
    version="$(sed -n 's/^version = "\(.*\)"$/\1/p' "$ROOT/rust/Cargo.toml" | head -n 1)"
    run jq -r '.bomFormat, .specVersion, .metadata.component.name, .metadata.component.version' "$BATS_FILE_TMPDIR/sbom.json"
    [ "$status" -eq 0 ]
    [ "$output" = "$(printf '%s\n' CycloneDX 1.5 libvirt-top "$version")" ]
}

@test "the SBOM has the crates of the binary with a license" {
    run jq -r '.components[] | select(.name == "ratatui" or .name == "virt-sys") | .name, (.licenses | length)' "$BATS_FILE_TMPDIR/sbom.json"
    [ "$status" -eq 0 ]
    [ "$output" = "$(printf '%s\n' ratatui 1 virt-sys 1)" ]
}

@test "the SBOM leaves out the crates that only the tests use, and the project itself" {
    run jq -r '.components[] | select(.name == "insta" or .name == "expectrl" or .name == "libvirt-top") | .name' "$BATS_FILE_TMPDIR/sbom.json"
    [ "$status" -eq 0 ]
    [ -z "$output" ]
}
