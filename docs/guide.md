<!-- ABOUTME: How to use libvirt_top: containers, keys, commands, reports, charts and the configuration. -->
<!-- ABOUTME: README.md has the installation and the first steps. -->

# Guide

```sh
libvirt-top                     # the TUI
libvirt-top -c qemu:///system   # against another host
```

## Containers

libvirt-top shows the LXC containers that libvirt manages. The list shows a
container icon before the name of each one. If the icons are off, it shows `ct`
after the name. Containers of other tools, such as Proxmox
or Incus, are not in libvirt, so libvirt-top does not show them.

```sh
libvirt-top                                       # the VMs and the containers
libvirt-top -c lxc:///system                      # only the containers
libvirt-top -c qemu:///system                     # only the VMs
libvirt-top -c lxc+ssh://root@server/system       # the containers of another host
```

Without `-c`, libvirt-top looks for containers on `lxc:///system` when it starts. It
adds that connection if a container is there, running or stopped. It does this
only when the `uri` option is `qemu:///system`. The headless reports then have
two hosts, so `--json` prints two lines.

A container has no balloon and no guest agent. On the machine libvirt-top runs on,
its numbers come from its cgroup:

- The used memory includes the file cache.
- The available memory is the free memory plus the memory the kernel can
  reclaim.
- The disk rates count each physical disk one time. The devices panel has no
  disk rows, because the cgroup has no disk names of the container.

For a container on another host, libvirt-top has only the numbers from libvirt. There
is no cache, no available memory and no pressure. The disk rates can be two
times too high, because libvirt also counts encrypted and LVM devices.

libvirt sends `shutdown` and `reboot` to the container's `/run/initctl`. If the
container does not have that file, libvirt can report success and do nothing.

`CPU%` is a share of the `<vcpu>` count in the container's XML. LXC does not
enforce that count. A container that uses more CPUs than the count shows 100%.

## Connection

The connection is read-only unless `--rw` is given, so the commands
that change a VM stay greyed out. `-d MS` sets the update interval, and
`-c URI` sets the connection.

`--guest-meminfo` also reads `/proc/meminfo` through the guest agent, for the
VMs on the screen. The devices panel then shows the memory and the swap of the
guest. The `guest_meminfo` option in the configuration file does the same for
each run. `guest_meminfo_ms` sets the interval between two reads. This function
needs `--rw` and works only in the TUI. The agent must allow `guest-file-open`,
`guest-file-read` and `guest-file-close`. Distributions often start the agent
with a narrow `--allow-rpcs` list, and libvirt-top says so in the events panel when
the agent refuses. NixOS sets that list in `services.qemuGuest`, other
distributions in `/etc/sysconfig/qemu-ga` or `/etc/default/qemu-guest-agent`.

Repeat `-c` to open several connections. If two URIs look identical after
their credentials are hidden, libvirt-top numbers the connection labels so each
keeps its own samples and commands.

## Keys

| Key                 | Action                                   |
| ------------------- | ---------------------------------------- |
| `tab` / `shift+tab` | next / previous panel                    |
| `j` `k` `↑` `↓`     | move through the list of the panel       |
| `1` – `7`           | sort by a column, press again to reverse |
| `0`                 | stop sorting                             |
| `/`                 | filter the VM list by name               |
| `#`                 | search the events                        |
| `i`                 | inspect the selected VM                  |
| `c`                 | connect to the selected VM or container  |
| `-` `=`             | the most rows the events panel takes     |
| `\`                 | hide or show the events panel            |
| `<` `>`             | make the VM list narrower or wider       |
| `[` `]`             | move the charts up or down               |
| `r`                 | reset the sizes of the panels            |
| `enter`             | show the commands of the selected VM     |
| `y`                 | confirm a command                        |
| `h`                 | help popup                               |
| `f`                 | redraw the screen                        |
| `m`                 | mouse capture on or off                  |
| `q`                 | quit                                     |
| `ctrl+c`            | quit                                     |
| `esc`               | close a popup                            |

Every key of that list can be changed in the configuration file.

Click a column heading to sort the VM list by that column. Click it again to
reverse the order. The `HOST` column has no key, so use the mouse to sort by it.
Press `0` to stop sorting.

The mouse operates the TUI too. Click a VM to open its commands, then click a
command to run it. In a popup, click a line to select it. Click outside the popup to close it. The wheel scrolls the VM
list or the text of the inspect popup.

Drag the border between two panels to change their size. This works for the VM
list, the events panel, the devices table and each chart. Press `r` to go back
to the automatic sizes. libvirt-top does not keep the sizes when you quit.

## Commands

Click a VM or a container, or press `enter`, to open its commands popup:

- `connect` opens its screen or its console, while it runs.
- `inspect` shows its XML and what the guest agent says.
- `start`, `shutdown`, `reboot`, `suspend` and `resume` are there when its state
  permits them.
- `set stats period` is there when it has a balloon.

Click a command, or select it with `j` and `k` and press `enter`. Press `esc` to
close the popup. The keys `c` and `i` also run `connect` and `inspect` directly
from the VM list.

All commands but `inspect` need `--rw`. Without it they are grey. A command that
changes the VM asks for confirmation first: `y` runs it, and `esc` or `n`
cancels it.

## Connect to a VM or a container

Press `c`, or run `connect` in the commands popup. This needs `--rw`, because a
screen or a console gives control of the guest.

libvirt-top shows what the guest has: its VNC display, its SPICE display and its
serial console. Select one with `j` and `k`, then press `enter`. If the guest
has only one of them, libvirt-top opens it immediately.

- **VNC and SPICE** open in `remote-viewer`, in a different window. libvirt-top
  continues to operate, and the window stays open when you quit libvirt-top. Install
  the `virt-viewer` package to get `remote-viewer`.
- **The serial console** opens with `virsh console` in the same terminal. Press
  `ctrl+]` to go back to libvirt-top. On Debian and Ubuntu, `virsh` is in the
  `libvirt-clients` package. A libvirt container has no display, so this is its
  only connection.

For a VM on a `qemu+ssh://` connection, libvirt-top opens an SSH tunnel to the
display. It uses the user, the port and the `keyfile` of the URI. SSH cannot ask
for a password here, so use a key or an agent.

libvirt-top does not open a display that has only a socket or a TLS port.

## Events

The events panel shows the domain events when libvirt sends them:

- lifecycle: defined, started, stopped, suspended, resumed, shut down or crashed
- reboot, clock change, watchdog, I/O error and graphics
- block job, disk change, tray change and disk threshold
- suspend and wakeup of the power management
- device added, device removed, or removal failed
- balloon, metadata and MAC address change, and the size of a memory device
- migration and memory failure
- connection and disconnection of the guest agent

The panel appears after the first event. Before that, the devices table is at
the top. The panel is as tall as its events, up to a maximum number of rows.
Set the maximum with `-` and `=`. The default is seven rows, which hold five
events. The devices table is below the panel.

A long reason wraps to the next lines. On a narrow panel, the reason starts on
the line below its event. If the panel is too short for all events, it shows the
newest ones.

An event id a host daemon does not know is skipped, so an older libvirt
only leaves those events out and keeps the rest.

## Headless report

`--once` samples twice, `--interval` milliseconds apart, so the CPU percentage
is a real delta, then prints the second sample and exits.

```sh
libvirt-top -c qemu:///system --once          # aligned table
libvirt-top -c qemu:///system --once --json   # JSON, one line per host
libvirt-top -c qemu:///system --prometheus    # Prometheus text format
```

`--prometheus` prints one sample in the Prometheus text format and exits, for
a node exporter that runs libvirt-top now and then.

`--once` without `--json` prints a host line and one row per domain. A domain
that is not running has no CPU percentage. The disk and network columns are
rates in bytes per second.

The JSON form is one line per run, and one line per host when there is more
than one:

```json
{
  "at_ms": 1002,
  "interval_ms": 1000,
  "host": {
    "uri": "test:///default",
    "cpus": 16,
    "memory_bytes": 6211407872,
    "available_bytes": 5234900992,
    "cpu_percent": 0.33557046979865773,
    "ksm_shared_bytes": 0,
    "hugepages_total": 0,
    "hugepages_free": 0,
    "vcpu_overcommit": 0.125,
    "memory_overcommit": 1.3829287609210152
  },
  "domains": [
    {
      "id": 1,
      "uuid": "6695eb01-f6a4-8304-79aa-97f2502e193f",
      "name": "test",
      "state": "running",
      "persistent": true,
      "vcpus": 2,
      "memory": {
        "used_bytes": null,
        "total_bytes": null,
        "free_bytes": null,
        "cache_bytes": null,
        "available_bytes": null,
        "max_bytes": 8589934592,
        "swap_in_bytes": null,
        "swap_out_bytes": null,
        "major_faults": null
      },
      "balloon": { "present": false, "stats_period_set": false },
      "kind": "vm",
      "os": null,
      "agent_connected": null,
      "cpu": { "time_ns": 1000000000000, "percent": 50.001447694150926 },
      "disk": {
        "read_bytes": 0,
        "write_bytes": 0,
        "read_per_s": 0.0,
        "write_per_s": 0.0
      },
      "net": { "rx_bytes": 0, "tx_bytes": 0, "rx_per_s": 0.0, "tx_per_s": 0.0 },
      "disks": [],
      "interfaces": [],
      "cgroup": {
        "memory_bytes": null,
        "swap_bytes": null,
        "zswap_bytes": null,
        "pressure": { "cpu": null, "memory": null, "io": null }
      }
    }
  ],
  "errors": []
}
```

`kind` is `vm` or `container`. `at_ms` is milliseconds since the sampler started, `interval_ms` the gap
between the two ticks, and `errors` lists the domains that could not be read
during the tick. A domain that fails never takes the whole sample down. The
URI of the host has no credentials in it, in the report as well as on the
screen.

## Charts

The VM list is at the top left. Beside it are the events panel and the devices
table: the guest's memory, then a row for each disk and each interface. These
panels take only the rows that they need. The charts of the selected VM use the
full width below them. They show the last two minutes of the CPU share, the
memory the guest uses, the disk rates and the network rates.

The charts show the selected VM. The device rows are a table with the columns
`NAME`, `SIZE` and `READINGS`, and one blank line between the parts.

- If the panel is too narrow for the address and the rates, it has no `SIZE`
  column.
- If the panel is too short for all the parts, it has no blank lines.
- If two memory readings do not fit in the `READINGS` column, each reading gets
  its own line.
- On a short panel, the last memory readings disappear first. The disks and the
  interfaces stay longer.

The VM list is as wide as its columns. The readings beside it get the remaining
width, so they become narrow first. On a wide screen, all the columns of the
list get an equal part of the free width.

Each `vnet` row shows the IP address above the MAC address in the `SIZE`
column when an IP address is available. Long addresses wrap to the next
line. libvirt-top checks the selected VM every `guest_meminfo_ms` milliseconds.

With `--rw`, libvirt-top first asks the guest agent for addresses. If the guest
and host use different interface names, libvirt-top matches the interfaces by
position. If the agent fails or returns no addresses, libvirt-top uses the same
sources as a read-only connection.

On a read-only connection, libvirt-top checks the host's DHCP leases and ARP
table. For each interface, libvirt-top prefers the DHCP lease. If the interface
has no lease, libvirt-top uses its ARP entry when available.

A terminal with fewer than about 34 lines has less space. The CPU chart and the
memory chart are then on one row. The events panel is not there, and its rows go to
the devices table. The devices table keeps its rows and the blank line
between them. On tall screens the events panel is shown, no taller than
set with `-` and `=`, and the charts are on two rows.

The memory chart needs the balloon, like the `MEM` column does: without it
the line stays empty.

## Hosts and operating systems

The `HOST` column shows the libvirt URI of the connection, for example
`qemu:///system`, `qemu:///session` or `lxc:///system`. It shows a maximum of 24
characters, and fewer on a narrow screen.

An icon before the name shows the operating system: Linux, macOS or Windows.
libvirt-top uses the first of these that gives an answer:

1. The libosinfo metadata in the XML. `virt-install` and virt-manager write it.
2. The devices in the XML: an Apple SMC is for macOS, and Hyper-V features are
   for Windows.
3. The name of the VM, for example `win11` or `ubuntu24-web`.

A VM has no icon if none of these gives an answer, or if it runs a different
system, such as FreeBSD. A container has a container icon. In the JSON report, `os` is `linux`, `macos`, `windows` or `null`.

The icons need a [Nerd Font](https://www.nerdfonts.com) in the terminal. Set
`os_icons = false` in the configuration file to hide them.

libvirt-top shows a microVM (`machine='microvm'`) if libvirt manages it. It does not
show a QEMU process that a different program started.

The header compares the vCPUs and the memory of the VMs with those of the host.
VMs that are shut off do not count.

## Memory

The `MEM` column shows the guest's memory use against its maximum, for
example `1.5G/4.0G` (`1.5 GiB/4.0 GiB` in the `--once` table). In the TUI its
second line shows free, cache and available memory as `f`, `c` and `a`, for
example `f1.2G c0.4G a1.5G`. The NAME column gets a green `✓` when libvirt
reports the guest agent channel as connected. This state comes from the live
domain XML, so it is also available on a read-only connection. A VM has no mark
if it has no channel, if it does not run, or if its agent is disconnected.

The used part comes from the balloon driver, so it needs two things in the VM:

- A balloon device. Without it, the used part is `n/a`.
- A balloon stats period. Without it, libvirt reports only the target of the
  balloon, and not the memory that the guest uses.

A VM that is shut off uses `0B`.

The bottom bar shows what the selected VM does not have. On a read-write
connection (`--rw`), libvirt-top can set the stats period. Select the command in
the commands popup and press `enter`. Then press `y` to start it.

When the balloon reports them, the details panel also shows the guest's total,
used, free, cache and available memory. `free` prints the same numbers, with one
difference. The cache here is only the page cache, so it can be slightly lower
than the buff/cache of `free`.

`--prometheus` exports `libvirt_top_domain_memory_total_bytes`,
`libvirt_top_domain_memory_used_bytes`, `libvirt_top_domain_memory_max_bytes`,
`libvirt_top_domain_memory_free_bytes`, `libvirt_top_domain_memory_cache_bytes` and
`libvirt_top_domain_memory_available_bytes`.

## Swap

The VM list has no swap column. libvirt-top knows the swap of the guest only
after the agent reads its `/proc/meminfo`, and this is off by default. If the
swap is known, the devices panel and the details popup show it.

Those numbers come from the guest agent's `/proc/meminfo`, so they need a
read-write connection and the `guest_meminfo` option: the `--guest-meminfo`
flag or `guest_meminfo = true` in the configuration file. The VMs on the
screen are then read every `guest_meminfo_ms` (10 seconds by default), and
inspecting a VM with `i` reads it at once. A guest whose agent refuses the
file keeps `-`, and the status line says why.

Reading a guest takes a round trip to its agent, which is why it is an option
and not on by default. A shut-off VM has no agent, so it has no guest memory
and swap either.

The details panel shows the host side instead: how much swap the VM's QEMU
process itself has moved to the host's swap. That is read from the process
cgroup, so it is only available for domains on the machine libvirt-top runs on.

The details panel also shows the guest's own swap in and swap out, summed by
the balloon driver since the guest booted. Those counters need the balloon
stats period, like the guest memory numbers do. They are activity, not the
current amount in swap: libvirt has no typed API for that.

For a container, `--prometheus` exports its swap as
`libvirt_top_domain_container_swap_bytes`.

`--prometheus` exports `libvirt_top_domain_qemu_swap_bytes` plus the
`libvirt_top_domain_guest_swap_in_bytes_total` and
`libvirt_top_domain_guest_swap_out_bytes_total` counters.

## Recording and replaying

`--record FILE` writes the samples of the run to a file, one JSON object per
line, with the version of the format in the first line. Use an unused path for
each capture.

`--replay FILE` reads the samples from the file and does not connect to
libvirt. Use it to examine an earlier run, or to test the charts without a
hypervisor.

```sh
libvirt-top -c qemu:///system --record run.jsonl
libvirt-top --replay run.jsonl
```

Run `libvirt-top --replay run.jsonl --incident-report --from-ms 10000 --to-ms 60000`
to rank VMs by peak CPU, peak swap rate and sustained memory pressure. The
optional bounds are inclusive milliseconds since each host's sampler started.
Swap uses the change in both directions between recorded counter readings.
Memory pressure ranks by the mean of recorded cgroup `some avg10` percentages
and shows the peak as well. Each row includes the host, peak time and number of
observations. Missing readings show as `n/a`. Add `--json` for structured output.

## Configuration

On the first run, libvirt-top writes `$XDG_CONFIG_HOME/libvirt-top/config.toml`
with the default values. A run without the UI also writes this file. Each value
is optional. An option on the command line has priority over the file.

Each key can have only one function. libvirt-top refuses a file that uses one
key two times. It also refuses the digits one to eight, because they sort the
VM list.

```toml
interval_ms = 1000
uri = "qemu:///system"

[keymap]
quit = "q"
help = "h"
filter = "/"
confirm = "y"
up = "k"
down = "j"
inspect = "i"
event_search = "#"

[colors]
header = "cyan"
running = "green"
```

These are the keys:

- `focus` is the border of the panel that gets the key presses.
- `highlight` is the background of the selected row. The text on it is black, so
  select a light colour.
- The other keys are `header`, `running`, `paused`, `stopped`, `error`,
  `warning`, `host`, `name`, `value`, `label` and `dim`.

A colour is a terminal name (`lightblue`) or an index (`208`).index (`208`).
