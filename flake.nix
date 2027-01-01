# ABOUTME: Nix flake for libvirt-top: the package and its NixOS overlay, the development shell
# ABOUTME: and the checks. Pins nixpkgs and supplies libvirt to the Rust workspace.

{
  description = "libvirt-top - a top-like TUI for libvirt VMs";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/48e834d301be73d566e432864f8165bab20bed56";

  outputs =
    { self, nixpkgs, ... }:
    let
      inherit ((nixpkgs.lib.importTOML ./rust/Cargo.toml).package) version;

      systems = [
        "x86_64-linux"
        "aarch64-linux"
      ];

      forAllSystems = f: nixpkgs.lib.genAttrs systems (system: f nixpkgs.legacyPackages.${system});

      mkRustPackage =
        pkgs: extra:
        pkgs.rustPlatform.buildRustPackage (
          {
            pname = "libvirt-top";
            inherit version;
            src = ./.;
            cargoRoot = "rust";
            buildAndTestSubdir = "rust";
            cargoLock.lockFile = ./rust/Cargo.lock;
            nativeBuildInputs = [ pkgs.pkg-config ];
            buildInputs = [ pkgs.libvirt ];
            # The TUI tests open a console with virsh.
            nativeCheckInputs = [ pkgs.libvirt ];
            meta.mainProgram = "libvirt-top";
          }
          // extra
        );
    in
    {
      packages = forAllSystems (pkgs: {
        default = mkRustPackage pkgs { };
      });

      # For a NixOS configuration: `nixpkgs.overlays = [ libvirt-top.overlays.default ];`
      # then `environment.systemPackages = [ pkgs.libvirt-top ];`. Built against the
      # configuration's own nixpkgs, so it links the libvirt the system runs.
      overlays.default = final: _prev: {
        libvirt-top = mkRustPackage final { };
      };

      devShells = forAllSystems (pkgs: {
        default = pkgs.mkShell {
          packages = with pkgs; [
            cargo
            rustc
            clippy
            rustfmt
            rust-analyzer
            pkg-config
            libvirt
            gcc
            # The test of the SBOM script.
            bats
            jq
          ];
        };
      });

      checks = forAllSystems (pkgs: {
        fmt = pkgs.stdenv.mkDerivation {
          pname = "libvirt-top-fmt";
          inherit version;
          src = ./.;
          nativeBuildInputs = with pkgs; [
            cargo
            rustfmt
          ];
          dontConfigure = true;
          buildPhase = ''
            runHook preBuild
            cd rust
            cargo fmt --all -- --check
            runHook postBuild
          '';
          installPhase = "touch $out";
        };

        clippy = mkRustPackage pkgs {
          pname = "libvirt-top-clippy";
          nativeBuildInputs = [
            pkgs.pkg-config
            pkgs.clippy
          ];
          buildPhase = ''
            runHook preBuild
            cd rust
            cargo clippy --offline --all-targets -- -D warnings
            runHook postBuild
          '';
          installPhase = "touch $out";
          doCheck = false;
        };

        tests = mkRustPackage pkgs { };

        # The packaged binary runs and reports the version in Cargo.toml.
        version = pkgs.runCommand "libvirt-top-version" { } ''
          output="$(${self.packages.${pkgs.stdenv.hostPlatform.system}.default}/bin/libvirt-top --version)"
          if [ "$output" != "libvirt-top ${version}" ]; then
            echo "expected 'libvirt-top ${version}', got '$output'" >&2
            exit 1
          fi
          touch $out
        '';
      });
    };
}
