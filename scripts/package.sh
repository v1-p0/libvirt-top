#!/usr/bin/env bash
# ABOUTME: Builds the libvirt-top release binary in the AlmaLinux 8 image and packages it as a deb, an rpm,
# ABOUTME: an Arch package, a tar archive and an AppImage for the host architecture, into dist/.

set -euo pipefail

NFPM_IMAGE="docker.io/goreleaser/nfpm:v2.48.0@sha256:d57a1452e7a019896b355f7b1ec67262278f6c503631f652d4fce7aef9ac8df7"
BUILD_IMAGE="localhost/libvirt-top-build"
APPIMAGE_IMAGE="localhost/libvirt-top-appimage"

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
dist="${LIBVIRT_TOP_DIST:-$root/dist}"
registry="${CARGO_HOME:-$HOME/.cargo}/registry"

case "$(uname -m)" in
    x86_64) arch=amd64 ;;
    aarch64) arch=arm64 ;;
    *)
        echo "unsupported architecture: $(uname -m)" >&2
        exit 1
        ;;
esac
version="$(sed -n 's/^version = "\(.*\)"$/\1/p' "$root/rust/Cargo.toml" | head -n 1)"

# A target directory of its own: the host's rust/target holds binaries linked
# against the host's newer glibc and libvirt.
mkdir -p "$root/rust/target/package" "$registry" "$dist"

# run_in IMAGE [buildah run options...] -- COMMAND...
# Runs COMMAND in a fresh working container of IMAGE, then removes it.
# buildah run ignores the image's entrypoint, so COMMAND names the program.
run_in() {
    local image="$1" container status=0
    local options=()
    shift
    while [ "$1" != -- ]; do
        options+=("$1")
        shift
    done
    shift
    container="$(buildah from --quiet "$image")"
    buildah run "${options[@]}" "$container" -- "$@" || status=$?
    buildah rm "$container" >/dev/null
    return "$status"
}

# --layers keeps each step's layer, so a rebuild with an unchanged
# Containerfile reuses them instead of reinstalling the toolchain.
buildah build --layers --tag "$BUILD_IMAGE" --file "$root/packaging/Containerfile.build" "$root/packaging"

# in_build_image COMMAND...
# Runs COMMAND with the sources at /src and the target directory at /target.
in_build_image() {
    run_in "$BUILD_IMAGE" \
        -v "$root/rust:/src:ro,z" \
        -v "$root/rust/target/package:/target:z" \
        -v "$root/packaging/appimage:/appimage:ro,z" \
        -v "$registry:/root/.cargo/registry:z" \
        -e CARGO_TARGET_DIR=/target \
        -- "$@"
}

in_build_image cargo build --release --locked --manifest-path /src/Cargo.toml

for packager in deb rpm archlinux; do
    run_in "$NFPM_IMAGE" \
        -v "$root:/work:ro,z" \
        -v "$dist:/dist:z" \
        --workingdir /work \
        -e ARCH="$arch" \
        -e VERSION="$version" \
        -- nfpm package --config packaging/nfpm.yaml --packager "$packager" --target /dist/
done

# The tar archive has only the binary, so it uses the libvirt of the host, as
# the packages do. The AUR package installs from it.
name="libvirt-top-$version-linux-$(uname -m)"
staging="$(mktemp -d)"
trap 'rm -rf "$staging"' EXIT
install -D -m 755 "$root/rust/target/package/release/libvirt-top" "$staging/$name/libvirt-top"
install -m 644 "$root/LICENSE" "$root/README.md" "$staging/$name/"
tar -czf "$dist/$name.tar.gz" -C "$staging" --owner=0 --group=0 --numeric-owner "$name"

# The AppImage brings its own libvirt. Only the last link differs from the
# build above: an RPATH to the packaged libraries. LD_LIBRARY_PATH would also
# reach virsh, ssh and remote-viewer, and break them. --disable-new-dtags makes
# it apply to the libraries of the libraries too.
# shellcheck disable=SC2016  # $ORIGIN is for the dynamic loader
in_build_image cargo rustc --release --locked --manifest-path /src/Cargo.toml --bin libvirt-top -- \
    -C 'link-args=-Wl,--disable-new-dtags,-rpath,$ORIGIN/../lib'
in_build_image /appimage/bundle.sh /target/release/libvirt-top /target/AppDir
appdir="$root/rust/target/package/AppDir"
install -m 755 "$root/packaging/appimage/AppRun" "$appdir/"
install -m 644 "$root/packaging/appimage/libvirt-top.desktop" "$root/packaging/appimage/libvirt-top.svg" "$appdir/"
ln -s libvirt-top.svg "$appdir/.DirIcon"

buildah build --layers --tag "$APPIMAGE_IMAGE" --file "$root/packaging/Containerfile.appimage" "$root/packaging"
run_in "$APPIMAGE_IMAGE" \
    -v "$appdir:/appdir:ro,z" \
    -v "$dist:/dist:z" \
    -- make-appimage /appdir "/dist/libvirt-top-$version-$(uname -m).AppImage"
