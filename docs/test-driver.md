# libvirt test driver notes

libvirt-top's integration tests run against libvirt's `test://` driver, so they need
no daemon and no VM. These are the behaviours the tests rely on, measured with
libvirt 12.2.

## `test:///default`

- One running domain, `test`: id 1, 2 vCPUs, 8 GiB maximum memory, 2 GiB
  current memory, one `vda` disk and one `testnet0` interface.
- Node info: 16 CPUs, 3 GiB memory. Spelled out as 2 nodes x 2 sockets x
  2 cores x 2 threads.
- `domstats` only returns `state.state` and `state.reason`. Everything else has
  to come from `virDomainGetInfo` (vCPUs, memory, CPU time).
- The driver reports no block or interface counters, so the disk and network
  columns stay at zero. The real values need a QEMU host.
- The driver has no balloon device, so the guest's memory use is unknown and
  the `MEM` column shows `n/a` against the maximum.
- CPU time advances in real time, although the domain does no work. So a CPU
  percentage over a real interval changes and is not zero. Tests check the range
  and not an exact value. The snapshots of the e2e tests hide the value.
- `virDomainSetMetadata` fires a `VIR_DOMAIN_EVENT_ID_METADATA_CHANGE` event
  that every connection in the process sees. The event tests use it to check
  a callback beyond the lifecycle ones.
- `virNodeGetFreeMemory` works.

## `test://<absolute path to an XML file>`

The file's root element is `<node>` and it contains normal `<domain>` elements.
To pin a lifecycle state, add the driver's namespace and a numeric
`virDomainState`:

```xml
<domain type='test' id='1' xmlns:test='http://libvirt.org/schemas/domain/test/1.0'>
  <name>alpha</name>
  ...
  <test:runstate>1</test:runstate>
</domain>
```

- `runstate` 1 is running, 3 paused, 5 shut off, 6 crashed.
- A domain without an `id` attribute can still be running. Use `runstate` to set
  the state. Shut-off domains have no id.
- If the file has no node-level elements, the driver uses the default CPU
  topology. But `virNodeGetFreeMemory` then fails ("an error occurred, but the
  cause is unknown") and prints through the default error handler of libvirt.
  For this reason, libvirt-top does not read the free host memory yet, and it
  installs a silent error handler.
- Each connection re-reads the file, so state changed over one connection is
  not visible to another.

The fixture `tests/fixtures/three-domains.xml` uses three domains in the
running, paused and shut-off states.
