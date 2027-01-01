#!/usr/bin/env bash
# ABOUTME: Writes a CycloneDX SBOM of the release binary to stdout: the crates that it contains, from Cargo.lock.
# ABOUTME: It leaves out the crates that only the tests and other platforms use. It needs cargo and jq.

set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
manifest="$root/rust/Cargo.toml"

# The dependency tree has the correct features and platforms. cargo metadata has the licenses.
crates="$(cargo tree --locked --manifest-path "$manifest" --edges normal --target "$(uname -m)-unknown-linux-gnu" \
    --prefix none --format '{p}' | awk '{ sub(/^v/, "", $2); print $1 "@" $2 }' | LC_ALL=C sort -u)"

cargo metadata --locked --format-version 1 --manifest-path "$manifest" | jq --arg crates "$crates" '
    ($crates | split("\n")) as $used
    | .resolve.root as $root
    | def component($type):
        { type: $type, name, version, purl: "pkg:cargo/\(.name)@\(.version)" }
        + { "bom-ref": "pkg:cargo/\(.name)@\(.version)" }
        + (if .license then { licenses: [{ expression: (.license | gsub("/"; " OR ")) }] } else {} end);
    {
        bomFormat: "CycloneDX",
        specVersion: "1.5",
        version: 1,
        metadata: { component: (.packages[] | select(.id == $root) | component("application")) },
        components: [
            .packages[]
            | select(.id != $root and ("\(.name)@\(.version)" | IN($used[])))
            | component("library")
        ]
    }'
