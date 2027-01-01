<!-- ABOUTME: How to build, test, package and release libvirt-top. -->
<!-- ABOUTME: docs/test-driver.md has the behavior of the libvirt test driver that the tests use. -->

# Development

You need Rust 1.88 or newer, `pkg-config` and the development files of libvirt. Or use Nix: `nix develop` opens a shell
with the pinned versions. The tests need no libvirt daemon, because they use the [test driver](test-driver.md) of libvirt.

```sh
make check    # format, clippy, types, tests and the secret scan
make e2e      # CLI end-to-end tests
make run      # start the UI
```

`make screenshot` makes the picture in `docs/images`. The VMs in it are invented. It needs `rsvg-convert`, ImageMagick and
the JetBrainsMono Nerd Font.

The full gate before a milestone is done:

```sh
cargo fmt --all --manifest-path rust/Cargo.toml -- --check
cargo clippy --manifest-path rust/Cargo.toml --all-targets -- -D warnings
cargo test --manifest-path rust/Cargo.toml
nix flake check
betterleaks fs --config .betterleaks.toml --no-banner .
```

The end-to-end test of the host needs a real libvirt host, so `cargo test` does
not run it. Set `LIBVIRT_TOP_E2E_URI` to the URI of the host and use
`make e2e-host`. On the host, in fish:

```fish
set -x LIBVIRT_TOP_E2E_URI qemu:///system
make e2e-host
```

Set `LIBVIRT_TOP_E2E_URI` to `lxc:///system` to test the containers. The host must
have a running container.

The tests check the JSON report and the IP address in the devices panel.
Set `LIBVIRT_TOP_E2E_DOMAIN` to select a running VM. Set `LIBVIRT_TOP_E2E_IPS` to a
comma-separated list of IPv4 addresses to check each address in the panel.
Set `LIBVIRT_TOP_E2E_RW=1` to repeat the panel test with a read-write connection.

The tests omit the URI from their messages because it can contain credentials.
The table, JSON report and Prometheus labels omit the username and password
from the URI.

## Packages

To build and test the packages on your computer, run `make package` and `make package-test`. Both need `buildah`.

## Release

1. Set the version in `rust/Cargo.toml` and `rust/Cargo.lock`.
2. Set the same version in `packaging/aur/libvirt-top-bin/PKGBUILD` and `.SRCINFO`, also in the two source URLs.
3. Add a section for the version to `CHANGELOG.md`. It becomes the release notes.
4. Merge the change into `main` and push the tag `vVERSION` of that commit.

The release workflow builds the packages and installs each one in a container of its distribution. Then it publishes them.

## Generated files

After each change on `main`, the pipeline generates [`docs/reference`](reference/README.md): pages for the crate and a list
of the files. To change a page, change its source.
