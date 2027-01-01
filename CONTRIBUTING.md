<!-- ABOUTME: How to report a bug and how to send a change to libvirt-top. -->
<!-- ABOUTME: Written in Simplified Technical English. -->

# Contribute

## Report a bug

Use the form for bug reports. Remove private data first: host names, IP and MAC addresses, user names and passwords in a URI.
A recording from `--record` contains the names and addresses of your VMs.

## Send a change

1. For a large change, open an issue first.
2. Write a test that fails without your change. [Development](docs/development.md) tells you how to run the tests.
3. Run `make lint typecheck test`.
4. Open the pull request. Tell us if you tested the change on a real host, and with which version of libvirt.

The maintainers work in a different repository and copy it to this one. They do not merge your pull request with the button.
They copy your change, name you in the commit message, and then close the pull request.

Your change gets the MIT license.
