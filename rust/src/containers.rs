// ABOUTME: The LXC containers of a libvirt host, read one by one.
// ABOUTME: libvirt's LXC driver has no bulk stats call, so this fills its record.

use std::collections::HashMap;

use virt::connect::Connect;
use virt::domain::Domain as LibvirtDomain;
use virt::error::Error as LibvirtError;
use virt::sys;

use crate::cgroup::ContainerCgroup;
use crate::domain_xml;
use crate::error::SourceError;
use crate::ffi::{self, DomainInfo, StatsRecord, TypedValue};
use crate::sample::Memory;

/// The connection of the VMs of this host, which the containers are added to.
const VMS_URI: &str = "qemu:///system";

/// The connection of the containers of this host.
const CONTAINERS_URI: &str = "lxc:///system";

/// What libvirt says about one container.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Container {
    /// The numbers under the names the bulk stats call gives them.
    pub record: StatsRecord,
    /// The memory it uses, in bytes, unless it is stopped.
    pub memory_bytes: Option<u64>,
    /// The memory it has in swap, in bytes, unless it is stopped.
    pub swap_bytes: Option<u64>,
}

/// The name of a container, with what was read or why it could not be.
type ReadContainer = (String, Result<Container, SourceError>);

/// The connections to open when the user named none.
///
/// The containers of a host are on a connection of their own, so it is added
/// to the one of the VMs when `has_containers` finds any there. A
/// configuration that names another host is left as it is.
pub fn default_uris(configured: &str, has_containers: impl FnOnce(&str) -> bool) -> Vec<String> {
    let mut uris = vec![configured.to_string()];
    if configured == VMS_URI && has_containers(CONTAINERS_URI) {
        uris.push(CONTAINERS_URI.to_string());
    }
    uris
}

/// Whether a connection has a domain, running or not.
///
/// A host without the driver has none, which is not an error.
pub fn has_domains(uri: &str) -> bool {
    ffi::silence_error_output();
    Connect::open_read_only(Some(uri))
        .and_then(|conn| Ok(conn.num_of_domains()? + conn.num_of_defined_domains()?))
        .is_ok_and(|count| count > 0)
}

/// Every container of a connection, by name.
///
/// One that cannot be read has its error, and does not take the others down.
pub(crate) fn read_all(conn: &Connect) -> Result<Vec<ReadContainer>, SourceError> {
    let domains = conn.list_all_domains(0).map_err(SourceError::libvirt)?;
    Ok(domains
        .iter()
        .map(|domain| {
            let name = domain.get_name().unwrap_or_default();
            let container = read(domain, &name).map_err(SourceError::libvirt);
            (name, container)
        })
        .collect())
}

/// Read one container.
///
/// A paused container keeps its counters: without them, its whole counters
/// would be the rate of the tick after it is resumed.
fn read(domain: &LibvirtDomain, name: &str) -> Result<Container, LibvirtError> {
    let info = domain.get_info()?;
    let xml = domain.get_xml_desc(0)?;
    let id = domain.get_id();

    let mut params = HashMap::new();
    let mut swap_bytes = None;
    if id.is_some() {
        // The empty name stands for all the disks: a container has
        // filesystems, not disks that can be told apart.
        if let Some(disk) = supported(domain, domain.get_block_stats(""))? {
            add(&mut params, "block.0.rd.bytes", disk.rd_bytes);
            add(&mut params, "block.0.wr.bytes", disk.wr_bytes);
        }

        let targets = domain_xml::interfaces(&xml)
            .into_iter()
            .filter_map(|interface| interface.target);
        for (index, target) in targets.enumerate() {
            let Some(net) = supported(domain, domain.interface_stats(&target))? else {
                continue;
            };
            params.insert(format!("net.{index}.name"), TypedValue::String(target));
            for (field, value) in [
                ("rx.bytes", net.rx_bytes),
                ("rx.pkts", net.rx_packets),
                ("rx.errs", net.rx_errs),
                ("rx.drop", net.rx_drop),
                ("tx.bytes", net.tx_bytes),
                ("tx.pkts", net.tx_packets),
                ("tx.errs", net.tx_errs),
                ("tx.drop", net.tx_drop),
            ] {
                add(&mut params, &format!("net.{index}.{field}"), value);
            }
        }

        // The LXC driver reports the swap in use under the tag of the
        // swapped in memory.
        swap_bytes = supported(domain, domain.memory_stats(0))?
            .unwrap_or_default()
            .iter()
            .find(|stat| stat.tag == sys::VIR_DOMAIN_MEMORY_STAT_SWAP_IN)
            .map(|stat| stat.val * 1024);
    }

    Ok(Container {
        record: StatsRecord {
            name: name.to_string(),
            info: DomainInfo {
                id,
                persistent: domain.is_persistent()?,
                uuid: domain.get_uuid_string()?,
                state: info.state,
                max_mem_kib: info.max_mem,
                nr_virt_cpu: info.nr_virt_cpu,
                cpu_time_ns: info.cpu_time,
            },
            xml: Some(xml),
            params,
        },
        memory_bytes: id.map(|_| info.memory * 1024),
        swap_bytes,
    })
}

/// The answer of a call that not every host supports.
///
/// A host can lack a cgroup controller, which leaves a number out. A container
/// that stopped in the meantime is an error, so its counters do not drop to
/// zero while it still counts as running.
fn supported<T>(
    domain: &LibvirtDomain,
    result: Result<T, LibvirtError>,
) -> Result<Option<T>, LibvirtError> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(_) if domain.is_active()? => Ok(None),
        Err(error) => Err(error),
    }
}

/// Keep a counter, unless the driver gave -1 for one it does not have.
fn add(params: &mut HashMap<String, TypedValue>, name: &str, value: i64) {
    if value >= 0 {
        params.insert(name.to_string(), TypedValue::Long(value));
    }
}

/// The memory of a container: its cgroup when it is on this machine, and
/// what libvirt says when it is not.
///
/// The used part has the caches in it, as it has for a VM.
pub(crate) fn memory(
    max_bytes: u64,
    used_bytes: Option<u64>,
    cgroup: Option<&ContainerCgroup>,
) -> Memory {
    let used = cgroup
        .and_then(|cgroup| cgroup.cgroup.memory_bytes)
        .or(used_bytes);
    let free = used.map(|used| max_bytes.saturating_sub(used));
    let reclaimable = cgroup.and_then(|cgroup| cgroup.reclaimable_bytes);
    Memory {
        used_bytes: used,
        total_bytes: used.map(|_| max_bytes),
        free_bytes: free,
        cache_bytes: cgroup.and_then(|cgroup| cgroup.cache_bytes),
        available_bytes: free
            .zip(reclaimable)
            .map(|(free, reclaimable)| (free + reclaimable).min(max_bytes)),
        max_bytes,
        ..Memory::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sample::Cgroup;

    /// The containers of a connection, all of them readable.
    fn containers(conn: &Connect) -> Vec<Container> {
        read_all(conn)
            .expect("list the domains")
            .into_iter()
            .map(|(name, container)| {
                container.unwrap_or_else(|error| panic!("{name} is not readable: {error}"))
            })
            .collect()
    }

    /// The test driver with the domains of the fixture. Each connection has its own domains.
    fn fixture_uri() -> String {
        let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../tests/fixtures/three-domains.xml")
            .canonicalize()
            .expect("the fixture exists");
        format!("test://{}", fixture.display())
    }

    #[test]
    fn the_domains_read_one_by_one_match_the_bulk_stats() {
        for uri in ["test:///default".to_string(), fixture_uri()] {
            let conn = Connect::open_read_only(Some(&uri)).expect("open the test driver");
            let mut bulk = ffi::all_domain_stats(&conn, sys::VIR_DOMAIN_STATS_STATE, 0)
                .expect("the bulk stats");
            let mut single = containers(&conn);
            bulk.sort_by(|left, right| left.name.cmp(&right.name));
            single.sort_by(|left, right| left.record.name.cmp(&right.record.name));

            assert_eq!(bulk.len(), single.len(), "{uri}");
            for (bulk, single) in bulk.iter().zip(&single) {
                assert_eq!(bulk.name, single.record.name);
                // The CPU time of the test driver is the clock.
                let mut info = single.record.info.clone();
                info.cpu_time_ns = bulk.info.cpu_time_ns;
                assert_eq!(bulk.info, info);
            }
        }
    }

    #[test]
    fn the_counters_have_the_names_of_the_bulk_stats() {
        let conn = Connect::open_read_only(Some("test:///default")).expect("open the test driver");
        let container = containers(&conn).remove(0);

        assert!(container.memory_bytes.is_some());
        // The test driver has no total of the disks, which leaves only that out.
        for name in ["net.0.name", "net.0.rx.bytes", "net.0.tx.bytes"] {
            assert!(
                container.record.params.contains_key(name),
                "{name} is missing: {:?}",
                container.record.params
            );
        }
    }

    #[test]
    fn a_paused_container_keeps_its_counters() {
        // All connections to test:///default share its domain, so a suspend there reaches other tests.
        let conn = Connect::open(Some(&fixture_uri())).expect("open the test driver");
        LibvirtDomain::lookup_by_name(&conn, "alpha")
            .and_then(|domain| domain.suspend())
            .expect("suspend the domain");

        let container = containers(&conn)
            .into_iter()
            .find(|container| container.record.name == "alpha")
            .expect("the suspended domain is listed");

        assert_eq!(container.record.info.state, sys::VIR_DOMAIN_PAUSED);
        assert!(container.memory_bytes.is_some());
        assert!(container.record.params.contains_key("net.0.rx.bytes"));
    }

    #[test]
    fn a_connection_is_asked_for_its_domains() {
        assert!(has_domains("test:///default"));
        assert!(!has_domains("test:///no/such/file.xml"));
    }

    #[test]
    fn the_containers_join_the_vms_of_this_host_only() {
        assert_eq!(
            default_uris("qemu:///system", |_| true),
            ["qemu:///system", "lxc:///system"]
        );
        assert_eq!(
            default_uris("qemu:///system", |_| false),
            ["qemu:///system"]
        );
        assert_eq!(
            default_uris("qemu+ssh://server/system", |_| true),
            ["qemu+ssh://server/system"]
        );
    }

    #[test]
    fn the_memory_of_a_local_container_comes_from_its_cgroup() {
        let cgroup = ContainerCgroup {
            cgroup: Cgroup {
                memory_bytes: Some(600),
                ..Cgroup::default()
            },
            cache_bytes: Some(200),
            reclaimable_bytes: Some(250),
            io_bytes: None,
        };

        let memory = memory(1000, Some(590), Some(&cgroup));

        assert_eq!(memory.used_bytes, Some(600));
        assert_eq!(memory.total_bytes, Some(1000));
        assert_eq!(memory.free_bytes, Some(400));
        assert_eq!(memory.cache_bytes, Some(200));
        assert_eq!(memory.available_bytes, Some(650));
        assert_eq!(memory.swap_in_bytes, None);
    }

    #[test]
    fn a_remote_container_has_only_what_libvirt_knows() {
        let memory = memory(1000, Some(590), None);

        assert_eq!(memory.used_bytes, Some(590));
        assert_eq!(memory.free_bytes, Some(410));
        assert_eq!(memory.cache_bytes, None);
        assert_eq!(memory.available_bytes, None);
    }

    #[test]
    fn a_stopped_container_uses_no_memory() {
        let memory = memory(1000, None, None);

        assert_eq!(memory.max_bytes, 1000);
        assert_eq!(memory.used_bytes, None);
        assert_eq!(memory.total_bytes, None);
    }
}
