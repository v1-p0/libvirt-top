<!-- ABOUTME: Start page of libvirt-top: what it shows, how to install it and the first steps. -->
<!-- ABOUTME: Written in Simplified Technical English. The full guide is docs/guide.md. -->
<!-- markdownlint-disable MD033 MD041 -->

<h1 align="center">
  <img src="assets/banner.svg" alt="libvirt-top" width="640">
</h1>

<p align="center">A top-like terminal UI for libvirt virtual machines and LXC containers.</p>
<!-- markdownlint-enable MD033 MD041 -->

- **Memory of the guest:** used, free, cache and available memory from the balloon driver and the guest agent.
- **Causes of a slow VM:** cgroup pressure, vCPU wait, disk latency and the overcommit of the host.
- **Charts and events:** two minutes of CPU, memory, disk and network, and the libvirt events as they occur.
- **Commands:** start, stop and suspend a VM, or open its screen or console.
- **Reports:** a table, JSON or Prometheus text without the UI, and recordings that you can replay.

It shows one or more hosts, local or by SSH. The connection is read-only until you give `--rw`.

![The terminal UI with invented VMs](docs/images/screenshot.webp)

## Requirements

- Linux on x86-64 or ARM64
- A host with libvirt 5.7.0 or newer, and QEMU or LXC
- Optional: a [Nerd Font](https://www.nerdfonts.com) for the icons, and `virt-viewer` for the screen of a VM

## Install

Download the package for your system from the [releases](https://github.com/v1-p0/libvirt-top/releases).
`SHA256SUMS` has the checksums.

| System                 | Command                                                              |
| ---------------------- | -------------------------------------------------------------------- |
| Debian 12, Ubuntu      | `sudo apt install ./libvirt-top_VERSION-1_amd64.deb`                 |
| Fedora, AlmaLinux 8    | `sudo dnf install ./libvirt-top-VERSION-1.x86_64.rpm`                |
| Arch Linux             | `sudo pacman -U libvirt-top-VERSION-1-x86_64.pkg.tar.zst`            |
| Nix                    | `nix profile install github:v1-p0/libvirt-top/vVERSION`          |
| Other, with libvirt    | Extract `libvirt-top-VERSION-linux-x86_64.tar.gz`, run `libvirt-top` |
| Other, without libvirt | Make `libvirt-top-VERSION-x86_64.AppImage` executable and run it     |

The AppImage has its own libvirt client library. The other packages use the library of the system.

On NixOS, add the flake as an input. Then add the overlay and the package:

```nix
nixpkgs.overlays = [ libvirt-top.overlays.default ];
environment.systemPackages = [ pkgs.libvirt-top ];
```

## Use

```sh
libvirt-top                                      # the VMs and containers of this host
libvirt-top -c qemu+ssh://root@server/system     # a different host
libvirt-top --rw                                 # permit the commands that change a VM
libvirt-top --once                               # print one report and exit
libvirt-top --prometheus                         # print the Prometheus metrics and exit
```

Press `h` for the keys, `enter` for the commands of the selected VM, and `q` to quit.

The memory of a VM needs a balloon device with a stats period. [Memory](docs/guide.md#memory) tells you how to set it.

## More information

- [Guide](docs/guide.md): keys, commands, reports, charts, memory and the configuration file
- [Development](docs/development.md) and [contributions](CONTRIBUTING.md)
- [Changelog](CHANGELOG.md): the changes of each version
- [Security](SECURITY.md): how to report a problem

## Disclaimer

AI tools helped to develop this project.

The license is [MIT](LICENSE). The interface follows [oxker](https://github.com/mrjackwills/oxker), but it shares no code with it.
The logo uses the tin of the [libvirt](https://libvirt.org) logo. This project is not a part of libvirt.
