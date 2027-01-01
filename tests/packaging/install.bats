#!/usr/bin/env bats
# ABOUTME: End-to-end test of the built packages: each is installed in a clean
# ABOUTME: container of its target distro and must run `libvirt-top --version`.

# The clean images have no libvirt, so `libvirt-top --version` only runs when the
# package's dependencies pulled the libvirt client libraries in.

DEBIAN_IMAGE="docker.io/library/debian:12@sha256:d74df7598108a173a621eda4d58a2adbf850b2d9a9d81bc2cca1a6c21174a880"
UBUNTU_IMAGE="docker.io/library/ubuntu:24.04@sha256:fe81560990fae86dc4743202b2cb4d3df98d0bcf949173cecef15ce1127ef852"
ALMA_IMAGE="docker.io/library/almalinux:8@sha256:768bedc30fe0a536adb0a65d2eddb7caad364e514fbddd0ae9e026975f590342"
ARCH_IMAGE="docker.io/library/archlinux:latest@sha256:7ce4d7b3fadf988721f261c0905557907eaa30f6edc3ada279b0515cdfe567bc"

setup_file() {
    local root
    root="$(cd "$BATS_TEST_DIRNAME/../.." && pwd)"
    export DIST="${LIBVIRT_TOP_DIST:-$root/dist}"
    VERSION="$(sed -n 's/^version = "\(.*\)"$/\1/p' "$root/rust/Cargo.toml" | head -n 1)"
    export VERSION
    export AUR="$root/packaging/aur/libvirt-top-bin"
}

# The one package in $DIST matching the glob, or a failure naming the glob.
package() {
    # The pattern is left unquoted on purpose: it is a glob.
    # shellcheck disable=SC2206
    local matches=("$DIST"/$1)
    if [ "${#matches[@]}" -ne 1 ] || [ ! -f "${matches[0]}" ]; then
        echo "expected exactly one package matching $DIST/$1" >&2
        return 1
    fi
    basename "${matches[0]}"
}

# Run the install command in a fresh working container of the image, with
# $DIST mounted at /dist, then remove the container.
install_and_run() {
    local image="$1" command="$2" container status=0
    # --quiet keeps the image pull progress out of the captured output.
    container="$(buildah from --quiet "$image")"
    buildah run -v "$DIST:/dist:ro,z" "$container" -- sh -c "{ $command; } >/dev/null 2>&1 && libvirt-top --version" || status=$?
    buildah rm "$container" >/dev/null
    return "$status"
}

# Run a command in a fresh working container of the image, with $DIST mounted
# at /dist and the AUR recipe at /aur, then remove the container.
run_in() {
    local image="$1" command="$2" container status=0
    container="$(buildah from --quiet "$image")"
    buildah run -v "$DIST:/dist:ro,z" -v "$AUR:/aur:ro,z" "$container" -- bash -euo pipefail -c "$command" || status=$?
    buildah rm "$container" >/dev/null
    return "$status"
}

deb_arch() {
    case "$(uname -m)" in
        x86_64) echo amd64 ;;
        aarch64) echo arm64 ;;
    esac
}

@test "the deb installs on Debian 12 and runs" {
    deb="$(package "libvirt-top_${VERSION}-*_$(deb_arch).deb")"
    run install_and_run "$DEBIAN_IMAGE" "apt-get update && apt-get install -y /dist/$deb"
    [ "$status" -eq 0 ]
    [ "$output" = "libvirt-top $VERSION" ]
}

@test "the deb installs on Ubuntu 24.04 and runs" {
    deb="$(package "libvirt-top_${VERSION}-*_$(deb_arch).deb")"
    run install_and_run "$UBUNTU_IMAGE" "apt-get update && apt-get install -y /dist/$deb"
    [ "$status" -eq 0 ]
    [ "$output" = "libvirt-top $VERSION" ]
}

@test "the rpm installs on AlmaLinux 8 and runs" {
    rpm="$(package "libvirt-top-${VERSION}-*.$(uname -m).rpm")"
    run install_and_run "$ALMA_IMAGE" "dnf install -y /dist/$rpm"
    [ "$status" -eq 0 ]
    [ "$output" = "libvirt-top $VERSION" ]
}

@test "the Arch package installs on Arch Linux and runs" {
    # Arch Linux publishes no official image for aarch64.
    if [ "$(uname -m)" != x86_64 ]; then
        skip "no official Arch Linux image for $(uname -m)"
    fi
    pkg="$(package "libvirt-top-${VERSION}-*-x86_64.pkg.tar.zst")"
    run install_and_run "$ARCH_IMAGE" "pacman -Sy --noconfirm && pacman -U --noconfirm /dist/$pkg"
    [ "$status" -eq 0 ]
    [ "$output" = "libvirt-top $VERSION" ]
}

@test "the tar archive runs on Debian 12 with the libvirt client library" {
    archive="$(package "libvirt-top-${VERSION}-linux-$(uname -m).tar.gz")"
    run run_in "$DEBIAN_IMAGE" "
        { apt-get update && apt-get install -y libvirt0; } >/dev/null 2>&1
        tar -xzf /dist/$archive -C /opt
        test -s /opt/libvirt-top-$VERSION-linux-$(uname -m)/LICENSE
        /opt/libvirt-top-$VERSION-linux-$(uname -m)/libvirt-top --version"
    [ "$status" -eq 0 ]
    [ "$output" = "libvirt-top $VERSION" ]
}

@test "the AppImage reads a host on Debian 12 without a libvirt package" {
    # A container has no FUSE, so the AppImage extracts itself.
    image="$(package "libvirt-top-${VERSION}-$(uname -m).AppImage")"
    run run_in "$DEBIAN_IMAGE" "
        ! ldconfig -p | grep libvirt || exit 1
        /dist/$image --appimage-extract-and-run --version
        /dist/$image --appimage-extract-and-run -c test:///default --once"
    [ "$status" -eq 0 ]
    [ "${lines[0]}" = "libvirt-top $VERSION" ]
    [[ "$output" == *"test:///default"* ]]
    [[ "$output" == *running* ]]
}

@test "the AppImage does not give its libraries to the programs it starts" {
    # libvirt-top starts virsh, ssh and remote-viewer, which need the libraries of the host.
    image="$(package "libvirt-top-${VERSION}-$(uname -m).AppImage")"
    run run_in "$DEBIAN_IMAGE" "
        cd /tmp
        /dist/$image --appimage-extract >/dev/null
        ! grep -r LD_LIBRARY_PATH squashfs-root/AppRun"
    [ "$status" -eq 0 ]
}

@test "the AUR package builds and runs on Arch Linux" {
    if [ "$(uname -m)" != x86_64 ]; then
        skip "no official Arch Linux image for $(uname -m)"
    fi
    archive="$(package "libvirt-top-${VERSION}-linux-x86_64.tar.gz")"
    # makepkg uses the archive beside the PKGBUILD and downloads nothing.
    run run_in "$ARCH_IMAGE" "
        {
            pacman -Syu --noconfirm --needed base-devel
            useradd --create-home builder
            echo 'builder ALL=(ALL) NOPASSWD: ALL' >/etc/sudoers.d/builder
            install -d -o builder /build
            install -o builder -m 644 /aur/PKGBUILD /dist/$archive /build
            cd /build
            runuser -u builder -- makepkg --syncdeps --install --noconfirm
        } >/tmp/log 2>&1 || { cat /tmp/log; exit 1; }
        test -s /usr/share/licenses/libvirt-top-bin/LICENSE
        libvirt-top --version"
    [ "$status" -eq 0 ]
    [ "$output" = "libvirt-top $VERSION" ]
}

@test "the .SRCINFO of the AUR package is up to date" {
    # The release job pushes both files and does not run makepkg.
    if [ "$(uname -m)" != x86_64 ]; then
        skip "no official Arch Linux image for $(uname -m)"
    fi
    run_in "$ARCH_IMAGE" "
        cp /aur/PKGBUILD /tmp
        cd /tmp
        runuser -u nobody -- makepkg --printsrcinfo >/tmp/expected
        [ \"\$(cat /aur/.SRCINFO)\" = \"\$(cat /tmp/expected)\" ]"
}
