<!-- ABOUTME: How to report a security problem in libvirt-top. -->
<!-- ABOUTME: Written in Simplified Technical English. -->

# Security

## Report a problem

Do not open a public issue for a security problem. On GitHub, open the tab "Security" of this repository and click
"Report a vulnerability". Only the maintainers can read that report.

Tell us the version, the steps and the effect of the problem. Do not send passwords, keys or recordings of your hosts.

Only the newest release gets corrections.

## What the access permits

- **`--rw`** gives control of the guests. Without it, the connection to libvirt is read-only.
- **`qemu:///system`** with write access is equivalent to root on the host. Give it only to users that you trust.
- **Recordings** contain the names, addresses and disk paths of your VMs as plain text.

The reports and the UI hide the user name and the password of a connection URI.
