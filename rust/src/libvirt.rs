// ABOUTME: libvirt data source: connect and turn one tick into a Sample.
// ABOUTME: Uses the safe virt crate where it works and ffi.rs for domstats.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use virt::connect::Connect;
use virt::domain::Domain as LibvirtDomain;
use virt::sys;

use crate::actions::Action;
use crate::cgroup::CgroupSource;
use crate::containers::{self, Container};
use crate::domain_xml;
use crate::error::SourceError;
use crate::ffi::{self, StatsRecord, TypedValue};
use crate::guest::{self, Address, GuestInfo};
use crate::meminfo::{self, MemInfo};
use crate::sample::{
    Balloon, Cgroup, Cpu, Disk, DiskStats, Domain, DomainCounters, DomainKind, DomainState,
    HostInfo, InterfaceStats, Memory, Net, OsFamily, RateHistory, Sample, split_results,
};
use crate::uri;

/// The domains of a tick by name, with the error of the ones not read.
type DomainResults = Vec<(String, Result<Domain, SourceError>)>;

/// The block and network counters of one domain, summed over its devices.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct IoCounters {
    /// Bytes read from the domain's disks.
    pub disk_read_bytes: u64,
    /// Bytes written to the domain's disks.
    pub disk_write_bytes: u64,
    /// Bytes received on the domain's interfaces.
    pub net_rx_bytes: u64,
    /// Bytes sent on the domain's interfaces.
    pub net_tx_bytes: u64,
}

/// The file the guest memory breakdown comes from.
const MEMINFO_PATH: &str = "/proc/meminfo";

/// How much of the file is asked for in one agent read.
const MEMINFO_READ_SIZE: u64 = 64 * 1024;

/// The most of the file libvirt-top accepts, so a strange guest cannot grow it.
const MEMINFO_MAX_BYTES: usize = 128 * 1024;

/// How many agent reads one file may take.
///
/// The agent reports the end of the file on the read after the last bytes, so
/// a file that fits in one read still takes two. The extra read is for a file
/// that is larger than asked for, which is then found to be too large.
const MEMINFO_MAX_READS: usize = 3;

/// A read-only (unless asked otherwise) connection to one libvirt host.
pub struct LibvirtSource {
    conn: Connect,
    /// Whether the connection may change the host, and ask the guest agent.
    read_write: bool,
    /// Whether the domains are LXC containers, which have no guest agent.
    containers: bool,
    shown_uri: String,
    local: bool,
    history: RateHistory,
    cgroups: CgroupSource,
    started: Instant,
    last_sample: Option<Instant>,
}

impl LibvirtSource {
    /// Connect to `uri`. Uses the read-only entry point unless `read_write`.
    pub fn open(uri: &str, read_write: bool) -> Result<Self, SourceError> {
        ffi::silence_error_output();
        let conn = if read_write {
            Connect::open(Some(uri))
        } else {
            Connect::open_read_only(Some(uri))
        }
        // The URI may carry credentials, which never belong in a message.
        .map_err(|error| SourceError::Connect(format!("{}: {error}", uri::redact(uri))))?;

        let containers = conn.get_type().is_ok_and(|kind| kind == "LXC");

        Ok(Self {
            conn,
            read_write,
            containers,
            shown_uri: uri::redact(uri),
            local: uri::is_local(uri),
            history: RateHistory::default(),
            cgroups: CgroupSource::new(),
            started: Instant::now(),
            last_sample: None,
        })
    }

    /// Collect one tick for every domain and the host.
    ///
    /// A domain that cannot be read is reported in `Sample::errors` instead of
    /// taking the whole tick down. Rates are `None` on the first call, and
    /// again whenever the counters cannot be trusted.
    pub fn sample(&mut self) -> Result<Sample, SourceError> {
        let now = Instant::now();
        let elapsed = self
            .last_sample
            .map(|last| now.duration_since(last))
            .unwrap_or_default();
        self.last_sample = Some(now);

        let results = if self.containers {
            self.container_results(elapsed)?
        } else {
            self.vm_results(elapsed)?
        };
        let (mut domains, errors) = split_results(results);
        domains.sort_by(|left, right| left.name.cmp(&right.name));

        let seen: HashSet<String> = domains.iter().map(|domain| domain.uuid.clone()).collect();
        self.history.prune(&seen);

        Ok(Sample {
            at_ms: self.started.elapsed().as_millis() as u64,
            interval_ms: elapsed.as_millis() as u64,
            host: self.host()?,
            domains,
            errors,
        })
    }

    /// Read every VM, with one call for all their stats.
    fn vm_results(&mut self, elapsed: Duration) -> Result<DomainResults, SourceError> {
        let stats = sys::VIR_DOMAIN_STATS_STATE
            | sys::VIR_DOMAIN_STATS_CPU_TOTAL
            | sys::VIR_DOMAIN_STATS_VCPU
            | sys::VIR_DOMAIN_STATS_BLOCK
            | sys::VIR_DOMAIN_STATS_INTERFACE
            | sys::VIR_DOMAIN_STATS_BALLOON;
        let flags = sys::VIR_CONNECT_GET_ALL_DOMAINS_STATS_ACTIVE
            | sys::VIR_CONNECT_GET_ALL_DOMAINS_STATS_INACTIVE;
        let records =
            ffi::all_domain_stats(&self.conn, stats, flags).map_err(SourceError::libvirt)?;
        // The QEMU processes of another host are not ours to look at.
        let cgroups = if self.local {
            self.cgroups.scan()
        } else {
            HashMap::new()
        };

        Ok(records
            .iter()
            .map(|record| (record.name.clone(), self.domain(record, elapsed, &cgroups)))
            .collect())
    }

    /// Read every container, one by one.
    fn container_results(&mut self, elapsed: Duration) -> Result<DomainResults, SourceError> {
        Ok(containers::read_all(&self.conn)?
            .into_iter()
            .map(|(name, container)| {
                let domain = container.and_then(|container| self.container(container, elapsed));
                (name, domain)
            })
            .collect())
    }

    /// Build one container from its record and, on this machine, its cgroup.
    fn container(
        &mut self,
        mut container: Container,
        elapsed: Duration,
    ) -> Result<Domain, SourceError> {
        let cgroup = container
            .record
            .info
            .id
            .filter(|_| self.local)
            .and_then(|pid| self.cgroups.container(pid));
        // libvirt adds up every device, so the bytes of a mapped disk are in
        // its total twice.
        if let Some((read, written)) = cgroup.as_ref().and_then(|cgroup| cgroup.io_bytes) {
            let params = &mut container.record.params;
            params.insert("block.0.rd.bytes".to_string(), TypedValue::ULong(read));
            params.insert("block.0.wr.bytes".to_string(), TypedValue::ULong(written));
        }

        let domain = self.domain(&container.record, elapsed, &HashMap::new())?;
        let memory = if domain.state == DomainState::Shutoff {
            domain.memory
        } else {
            containers::memory(
                container.record.info.max_mem_kib * 1024,
                container.memory_bytes,
                cgroup.as_ref(),
            )
        };
        Ok(Domain {
            kind: DomainKind::Container,
            // A container runs on the kernel of its host, which is Linux.
            os: Some(OsFamily::Linux),
            memory,
            // There is only a total, which says nothing about a disk.
            disks: Vec::new(),
            cgroup: cgroup.map_or_else(
                || Cgroup {
                    swap_bytes: container.swap_bytes,
                    ..Cgroup::default()
                },
                |cgroup| cgroup.cgroup,
            ),
            ..domain
        })
    }

    /// Build one domain from its stats record and `virDomainGetInfo`.
    fn domain(
        &mut self,
        record: &StatsRecord,
        elapsed: Duration,
        cgroups: &HashMap<String, Cgroup>,
    ) -> Result<Domain, SourceError> {
        let info = &record.info;

        let state = DomainState::from_libvirt(
            record
                .params
                .get("state.state")
                .and_then(|value| value.as_u64())
                .map_or(info.state, |value| value as u32),
        );
        let vcpus = record
            .params
            .get("vcpu.current")
            .and_then(|value| value.as_u64())
            .map_or(info.nr_virt_cpu, |value| value as u32);
        let time_ns = record
            .params
            .get("cpu.time")
            .and_then(|value| value.as_u64())
            .unwrap_or(info.cpu_time_ns);
        let io = io_counters(&record.params);
        let (mut memory, balloon) = memory_of(&record.params, info.max_mem_kib);
        // libvirt reports the balloon target of a VM that is shut off, which
        // is what it gets at its next start and not what it uses.
        if state == DomainState::Shutoff {
            memory.used_bytes = Some(0);
        }
        let agent_connected = record.xml.as_deref().and_then(domain_xml::guest_agent);
        let disks = disks_of(&record.params);
        let interfaces = interfaces_of(
            &record.params,
            &domain_xml::interfaces(record.xml.as_deref().unwrap_or_default()),
        );

        let id = info.id;
        let uuid = if info.uuid.is_empty() {
            format!("{}:{}", self.shown_uri, record.name)
        } else {
            info.uuid.clone()
        };
        let persistent = info.persistent;

        let counters = DomainCounters {
            uuid: uuid.clone(),
            id,
            cpu_time_ns: time_ns,
            disk_read_bytes: io.disk_read_bytes,
            disk_write_bytes: io.disk_write_bytes,
            net_rx_bytes: io.net_rx_bytes,
            net_tx_bytes: io.net_tx_bytes,
        };
        let rates = self.history.rate(&counters, vcpus, elapsed);
        let percent = match state {
            DomainState::Running => rates.cpu_percent,
            _ => None,
        };

        let cgroup = cgroups.get(&uuid).cloned().unwrap_or_default();

        Ok(Domain {
            id,
            uuid,
            name: record.name.clone(),
            state,
            persistent,
            vcpus,
            memory,
            balloon,
            kind: DomainKind::Vm,
            os: domain_xml::os_family(record.xml.as_deref().unwrap_or_default(), &record.name),
            agent_connected,
            cpu: Cpu {
                time_ns: Some(time_ns),
                percent,
            },
            disk: Disk {
                read_bytes: io.disk_read_bytes,
                write_bytes: io.disk_write_bytes,
                read_per_s: rates.disk_read_per_s,
                write_per_s: rates.disk_write_per_s,
            },
            net: Net {
                rx_bytes: io.net_rx_bytes,
                tx_bytes: io.net_tx_bytes,
                rx_per_s: rates.net_rx_per_s,
                tx_per_s: rates.net_tx_per_s,
            },
            disks,
            interfaces,
            cgroup,
        })
    }

    /// Whether the host is the machine libvirt-top runs on.
    pub fn is_local(&self) -> bool {
        self.local
    }

    /// What the guest agent of a domain says about itself.
    ///
    /// Without a guest agent, or when it does not answer, this fails and the
    /// caller shows that instead.
    pub fn guest(&self, name: &str) -> Result<GuestInfo, SourceError> {
        let domain =
            LibvirtDomain::lookup_by_name(&self.conn, name).map_err(SourceError::libvirt)?;
        let parameters = ffi::guest_info(domain.as_ptr()).map_err(SourceError::libvirt)?;
        Ok(guest::parse(&parameters))
    }

    /// The addresses of a guest's interfaces.
    ///
    /// A read-write connection asks the guest agent, which answers
    /// `guest-network-get-interfaces` in one reply, so this is one round
    /// trip, not a file read. It needs a running agent that allows the
    /// command. On a read-only connection, or if the agent returns no
    /// addresses, use DHCP leases and fill missing interfaces from ARP. A
    /// container has no agent, so it is not asked.
    pub fn interfaces(&self, name: &str) -> Result<Vec<Address>, SourceError> {
        let domain =
            LibvirtDomain::lookup_by_name(&self.conn, name).map_err(SourceError::libvirt)?;
        let mut agent_error = None;
        if self.read_write && !self.containers {
            match agent_command(&domain, "guest-network-get-interfaces") {
                Ok(reply) => {
                    let addresses = guest::parse_interfaces(&reply);
                    if !addresses.is_empty() {
                        return Ok(addresses);
                    }
                }
                Err(error) => agent_error = Some(error),
            }
        }
        let read = |source| {
            domain
                .interface_addresses(source, 0)
                .map(|interfaces| host_addresses(&interfaces))
                .map_err(SourceError::libvirt)
        };
        let addresses = merge_host_addresses(
            read(sys::VIR_DOMAIN_INTERFACE_ADDRESSES_SRC_LEASE),
            read(sys::VIR_DOMAIN_INTERFACE_ADDRESSES_SRC_ARP),
        )?;
        if addresses.is_empty()
            && let Some(error) = agent_error
        {
            return Err(error);
        }
        Ok(addresses)
    }

    /// The memory and swap numbers of a guest, from its /proc/meminfo.
    ///
    /// This is the only way to see the current swap use of a guest: libvirt's
    /// typed APIs only report the swap activity of the balloon. It needs a
    /// read-write connection, a running guest agent and an agent that allows
    /// guest-file-open. The path is fixed, so the guest cannot choose a file.
    pub fn meminfo(&self, name: &str) -> Result<MemInfo, SourceError> {
        self.meminfo_of(name, MEMINFO_PATH)
    }

    /// Read one path of a guest through the agent, as `meminfo` does.
    ///
    /// Only the tests name another file than /proc/meminfo.
    pub fn meminfo_of(&self, name: &str, path: &str) -> Result<MemInfo, SourceError> {
        let domain =
            LibvirtDomain::lookup_by_name(&self.conn, name).map_err(SourceError::libvirt)?;
        let handle = agent_file_open(&domain, path)?;

        let result = (|| {
            let mut bytes = Vec::new();
            let mut eof = false;
            for _ in 0..MEMINFO_MAX_READS {
                let (chunk, end) = agent_file_read(&domain, handle)?;
                bytes.extend_from_slice(&chunk);
                if bytes.len() > MEMINFO_MAX_BYTES || (chunk.is_empty() && !end) {
                    return Err(SourceError::Action(
                        "the guest's /proc/meminfo is too large".to_string(),
                    ));
                }
                eof = end;
                if eof {
                    break;
                }
            }
            if !eof {
                return Err(SourceError::Action(
                    "the guest's /proc/meminfo could not be read to the end".to_string(),
                ));
            }
            let text = String::from_utf8(bytes).map_err(|_| {
                SourceError::Action("the guest's /proc/meminfo is not UTF-8".to_string())
            })?;
            let info = meminfo::parse(&text);
            if info.is_empty() {
                return Err(SourceError::Action(
                    "the guest's /proc/meminfo had no memory numbers".to_string(),
                ));
            }
            Ok(info)
        })();

        // The handle belongs to the guest, so it is closed even when reading
        // the file failed.
        agent_file_close(&domain, handle);
        result
    }

    /// The XML of a domain, as libvirt has it.
    pub fn xml(&self, name: &str) -> Result<String, SourceError> {
        let domain =
            LibvirtDomain::lookup_by_name(&self.conn, name).map_err(SourceError::libvirt)?;
        domain.get_xml_desc(0).map_err(SourceError::libvirt)
    }

    /// Run an action on a domain.
    ///
    /// The lifecycle actions need a read-write connection and a domain that is
    /// in the right state for them.
    pub fn run_action(&self, name: &str, action: &Action) -> Result<(), SourceError> {
        let domain =
            LibvirtDomain::lookup_by_name(&self.conn, name).map_err(SourceError::libvirt)?;
        match action {
            Action::SetStatsPeriod(period) => {
                let period = i32::try_from(*period).map_err(|_| {
                    SourceError::Action("the stats period is too large".to_string())
                })?;
                ffi::set_memory_stats_period(domain.as_ptr(), period).map_err(SourceError::libvirt)
            }
            Action::Start => domain.create().map(|_| ()).map_err(SourceError::libvirt),
            Action::Shutdown => domain.shutdown().map(|_| ()).map_err(SourceError::libvirt),
            Action::Reboot => domain.reboot(0).map_err(SourceError::libvirt),
            Action::Suspend => domain.suspend().map(|_| ()).map_err(SourceError::libvirt),
            Action::Resume => domain.resume().map(|_| ()).map_err(SourceError::libvirt),
        }
    }

    /// Set the balloon stats period of a domain, in seconds.
    ///
    /// Needs a read-write connection and a domain with a balloon device.
    pub fn set_memory_stats_period(&self, name: &str, period: i64) -> Result<(), SourceError> {
        let domain =
            LibvirtDomain::lookup_by_name(&self.conn, name).map_err(SourceError::libvirt)?;
        let period = i32::try_from(period)
            .map_err(|_| SourceError::Action("the stats period is too large".to_string()))?;
        ffi::set_memory_stats_period(domain.as_ptr(), period).map_err(SourceError::libvirt)
    }

    /// Host totals for the header.
    fn host(&self) -> Result<HostInfo, SourceError> {
        let info = self.conn.get_node_info().map_err(SourceError::libvirt)?;

        Ok(HostInfo {
            uri: self.shown_uri.clone(),
            cpus: info.cpus,
            memory_bytes: info.memory * 1024,
            available_bytes: None,
            cpu_percent: None,
            ksm_shared_bytes: None,
            hugepages_total: None,
            hugepages_free: None,
            vcpu_overcommit: None,
            memory_overcommit: None,
        })
    }
}

/// The disks of a domain, from the block stats.
///
/// libvirt reports one group per block device: `block.<n>.rd.bytes` and
/// friends. The sizes are in bytes.
fn disks_of(params: &HashMap<String, TypedValue>) -> Vec<DiskStats> {
    let mut fields: BTreeMap<usize, BTreeMap<&str, u64>> = BTreeMap::new();
    let mut names: BTreeMap<usize, String> = BTreeMap::new();

    for (name, value) in params {
        let Some((index, field)) = indexed(name, "block.") else {
            continue;
        };
        if field == "name" {
            if let TypedValue::String(text) = value {
                names.insert(index, text.clone());
            }
            continue;
        }
        let Some(number) = value.as_u64() else {
            continue;
        };
        fields.entry(index).or_default().insert(field, number);
    }

    fields
        .into_iter()
        .map(|(index, fields)| {
            let read_requests = fields.get("rd.reqs").copied().unwrap_or(0);
            let write_requests = fields.get("wr.reqs").copied().unwrap_or(0);
            let read_time_ns = fields.get("rd.times").copied().unwrap_or(0);
            let write_time_ns = fields.get("wr.times").copied().unwrap_or(0);
            DiskStats {
                name: names
                    .get(&index)
                    .cloned()
                    .unwrap_or_else(|| format!("disk {index}")),
                read_bytes: fields.get("rd.bytes").copied().unwrap_or(0),
                write_bytes: fields.get("wr.bytes").copied().unwrap_or(0),
                read_requests,
                write_requests,
                read_time_ns,
                write_time_ns,
                read_latency_ms: latency(read_time_ns, read_requests),
                write_latency_ms: latency(write_time_ns, write_requests),
                allocation_bytes: fields.get("allocation").copied(),
                capacity_bytes: fields.get("capacity").copied(),
                physical_bytes: fields.get("physical").copied(),
            }
        })
        .collect()
}

/// The interfaces of a domain, from the network stats.
///
/// libvirt reports one group per interface: `net.<n>.rx.bytes` and friends,
/// with the name of the device in `net.<n>.name`. The MAC address and the
/// network are not in the stats, so they come from the domain XML, matched by
/// the name of the device.
fn interfaces_of(
    params: &HashMap<String, TypedValue>,
    xml: &[domain_xml::Interface],
) -> Vec<InterfaceStats> {
    let mut fields: BTreeMap<usize, BTreeMap<&str, u64>> = BTreeMap::new();
    let mut names: BTreeMap<usize, String> = BTreeMap::new();

    for (name, value) in params {
        let Some((index, field)) = indexed(name, "net.") else {
            continue;
        };
        if field == "name" {
            if let TypedValue::String(text) = value {
                names.insert(index, text.clone());
            }
            continue;
        }
        let Some(number) = value.as_u64() else {
            continue;
        };
        fields.entry(index).or_default().insert(field, number);
    }

    let described: BTreeMap<&str, &domain_xml::Interface> = xml
        .iter()
        .filter_map(|interface| {
            interface
                .target
                .as_deref()
                .map(|target| (target, interface))
        })
        .collect();

    fields
        .into_iter()
        .map(|(index, fields)| {
            let name = names.get(&index);
            let described = name.and_then(|name| described.get(name.as_str()));
            InterfaceStats {
                name: name.cloned(),
                mac: described.and_then(|interface| interface.mac.clone()),
                network: described.and_then(|interface| interface.network.clone()),
                rx_bytes: fields.get("rx.bytes").copied().unwrap_or(0),
                tx_bytes: fields.get("tx.bytes").copied().unwrap_or(0),
                rx_packets: fields.get("rx.pkts").copied().unwrap_or(0),
                tx_packets: fields.get("tx.pkts").copied().unwrap_or(0),
                rx_errors: fields.get("rx.errs").copied().unwrap_or(0),
                tx_errors: fields.get("tx.errs").copied().unwrap_or(0),
                rx_dropped: fields.get("rx.drop").copied().unwrap_or(0),
                tx_dropped: fields.get("tx.drop").copied().unwrap_or(0),
            }
        })
        .collect()
}

/// The index and the field of a parameter with a per-device name.
fn indexed<'a>(name: &'a str, prefix: &str) -> Option<(usize, &'a str)> {
    let rest = name.strip_prefix(prefix)?;
    let (index, field) = rest.split_once('.')?;
    Some((index.parse().ok()?, field))
}

/// The average time a request took, in milliseconds.
fn latency(time_ns: u64, requests: u64) -> Option<f64> {
    if requests == 0 {
        return None;
    }
    Some(time_ns as f64 / requests as f64 / 1_000_000.0)
}

/// Send one command to the guest agent and return its JSON reply.
fn agent_command(domain: &LibvirtDomain, command: &str) -> Result<Value, SourceError> {
    let response = domain
        .qemu_agent_command(command, sys::VIR_DOMAIN_QEMU_AGENT_COMMAND_DEFAULT, 0)
        .map_err(SourceError::libvirt)?;
    agent_reply(&response)
}

fn merge_host_addresses(
    leased: Result<Vec<Address>, SourceError>,
    seen: Result<Vec<Address>, SourceError>,
) -> Result<Vec<Address>, SourceError> {
    match (leased, seen) {
        (Ok(mut leases), Ok(mut arp)) => {
            arp.retain(|entry| {
                !leases
                    .iter()
                    .any(|lease| lease.interface == entry.interface)
            });
            leases.extend(arp);
            Ok(leases)
        }
        (Ok(addresses), Err(error)) | (Err(error), Ok(addresses)) => {
            if addresses.is_empty() {
                Err(error)
            } else {
                Ok(addresses)
            }
        }
        (Err(error), Err(_)) => Err(error),
    }
}

/// The addresses the host found for a domain, in the DHCP leases of its
/// networks or in its ARP table.
///
/// They carry the names the host gave the interfaces (`vnet0`), not the
/// guest's. The ARP table knows no prefix and says 0, which is read as none.
/// The leases are written from what the guest asked for, so every value is
/// cleaned like the agent's.
fn host_addresses(interfaces: &[virt::domain::Interface]) -> Vec<Address> {
    let mut addresses = Vec::new();
    for interface in interfaces {
        let name = guest::clean(&interface.name);
        for listed in &interface.addrs {
            let address = guest::clean(&listed.addr);
            if address.is_empty() {
                continue;
            }
            let (family, kind) = if listed.typed == sys::VIR_IP_ADDR_TYPE_IPV4 as i64 {
                (Some(4), "ipv4")
            } else if listed.typed == sys::VIR_IP_ADDR_TYPE_IPV6 as i64 {
                (Some(6), "ipv6")
            } else {
                (None, "")
            };
            addresses.push(Address {
                interface: (!name.is_empty()).then(|| name.clone()),
                address,
                family,
                prefix: u32::try_from(listed.prefix)
                    .ok()
                    .filter(|prefix| *prefix > 0),
                kind: kind.to_string(),
            });
        }
    }
    addresses
}

/// Read the agent's JSON reply, turning its error into a status message.
fn agent_reply(response: &str) -> Result<Value, SourceError> {
    let value: Value = serde_json::from_str(response).map_err(|_| {
        SourceError::Action("the guest agent sent a reply that is not JSON".to_string())
    })?;
    if let Some(error) = value.get("error") {
        let description = guest::clean(
            error
                .get("desc")
                .and_then(Value::as_str)
                .unwrap_or("the command failed"),
        );
        // The agent's allow-list is the usual reason a file read is refused,
        // and what to add to it is not obvious from the agent's own wording.
        if description.contains("guest-file-open") && description.contains("disabled") {
            return Err(SourceError::Action(
                "the guest agent has guest-file-open disabled: add guest-file-open, \
                 guest-file-read and guest-file-close to the agent's --allow-rpcs"
                    .to_string(),
            ));
        }
        return Err(SourceError::Action(format!(
            "the guest agent refused the command: {description}"
        )));
    }
    Ok(value)
}

/// The file handle in a `guest-file-open` reply.
fn agent_file_handle(reply: &Value) -> Result<i64, SourceError> {
    let handle = reply.get("return").and_then(Value::as_i64).ok_or_else(|| {
        SourceError::Action("the guest agent did not return a file handle".to_string())
    })?;
    if handle < 0 {
        return Err(SourceError::Action(
            "the guest agent returned a negative file handle".to_string(),
        ));
    }
    Ok(handle)
}

/// The bytes and the end-of-file flag in a `guest-file-read` reply.
fn agent_file_chunk(reply: &Value) -> Result<(Vec<u8>, bool), SourceError> {
    let result = reply.get("return").ok_or_else(|| {
        SourceError::Action("the guest agent did not return the file contents".to_string())
    })?;
    let count = result.get("count").and_then(Value::as_u64).ok_or_else(|| {
        SourceError::Action("the guest agent did not return a byte count".to_string())
    })?;
    let encoded = result
        .get("buf-b64")
        .and_then(Value::as_str)
        .ok_or_else(|| {
            SourceError::Action("the guest agent did not return the file contents".to_string())
        })?;
    if encoded.len() > MEMINFO_MAX_BYTES {
        return Err(SourceError::Action(
            "the guest agent returned a chunk that is too large".to_string(),
        ));
    }
    let bytes = meminfo::decode_base64(encoded).ok_or_else(|| {
        SourceError::Action("the guest agent returned invalid base64".to_string())
    })?;
    if bytes.len() as u64 != count {
        return Err(SourceError::Action(
            "the guest agent returned the wrong number of bytes".to_string(),
        ));
    }
    // The agent leaves `eof` out of a chunk that is not the last one, so a
    // missing flag means there is more to read.
    let eof = result.get("eof").and_then(Value::as_bool).unwrap_or(false);
    Ok((bytes, eof))
}

/// Open a file in the guest, returning the agent's handle.
fn agent_file_open(domain: &LibvirtDomain, path: &str) -> Result<i64, SourceError> {
    let command = json!({
        "execute": "guest-file-open",
        "arguments": { "path": path, "mode": "r" },
    })
    .to_string();
    let reply = agent_command(domain, &command)?;
    agent_file_handle(&reply)
}

/// Read one chunk of an open guest file.
fn agent_file_read(domain: &LibvirtDomain, handle: i64) -> Result<(Vec<u8>, bool), SourceError> {
    let command = json!({
        "execute": "guest-file-read",
        "arguments": { "handle": handle, "count": MEMINFO_READ_SIZE },
    })
    .to_string();
    let reply = agent_command(domain, &command)?;
    agent_file_chunk(&reply)
}

/// Close an open guest file, ignoring a failure.
fn agent_file_close(domain: &LibvirtDomain, handle: i64) {
    let command = json!({
        "execute": "guest-file-close",
        "arguments": { "handle": handle },
    })
    .to_string();
    let _ = agent_command(domain, &command);
}

/// The memory of one domain, from the balloon stats and the domain info.
///
/// The hypervisor only knows how much memory it reserved, which is the
/// maximum unless the guest gave some back. The balloon driver is what tells
/// us what the guest really uses, and the detailed numbers need a stats
/// period on the domain.
fn memory_of(params: &HashMap<String, TypedValue>, max_mem_kib: u64) -> (Memory, Balloon) {
    let current = params
        .get("balloon.current")
        .and_then(|value| value.as_u64());
    let unused = params
        .get("balloon.unused")
        .and_then(|value| value.as_u64());
    let available = params
        .get("balloon.available")
        .and_then(|value| value.as_u64());
    let max_kib = params
        .get("balloon.maximum")
        .and_then(|value| value.as_u64())
        .unwrap_or(max_mem_kib);

    let used_kib = match unused {
        // The guest told us how much of its memory it is not using. The
        // memory it can see is what it gets, not the maximum, because the
        // balloon may have been inflated above it.
        Some(unused) => Some(available.unwrap_or(max_kib).saturating_sub(unused)),
        // Without a stats period we only know the target the guest asked for.
        None => current,
    };

    (
        Memory {
            used_bytes: used_kib.map(|kib| kib * 1024),
            total_bytes: available.map(|kib| kib * 1024),
            free_bytes: unused.map(|kib| kib * 1024),
            cache_bytes: params
                .get("balloon.disk_caches")
                .and_then(|value| value.as_u64())
                .map(|kib| kib * 1024),
            available_bytes: params
                .get("balloon.usable")
                .and_then(|value| value.as_u64())
                .map(|kib| kib * 1024),
            max_bytes: max_kib * 1024,
            swap_in_bytes: params
                .get("balloon.swap_in")
                .and_then(|value| value.as_u64())
                .map(|kib| kib * 1024),
            swap_out_bytes: params
                .get("balloon.swap_out")
                .and_then(|value| value.as_u64())
                .map(|kib| kib * 1024),
            major_faults: params
                .get("balloon.major_fault")
                .and_then(|value| value.as_u64()),
        },
        Balloon {
            present: current.is_some() || unused.is_some(),
            stats_period_set: unused.is_some(),
        },
    )
}

/// Sum the disk and network counters of one domain.
///
/// libvirt reports one group per device: `block.<n>.rd.bytes` for the disks
/// and `net.<n>.rx.bytes` for the interfaces.
fn io_counters(params: &HashMap<String, TypedValue>) -> IoCounters {
    let mut io = IoCounters::default();
    for (name, value) in params {
        let Some(bytes) = value.as_u64() else {
            continue;
        };
        if let Some(rest) = name.strip_prefix("block.") {
            if rest.ends_with(".rd.bytes") {
                io.disk_read_bytes += bytes;
            } else if rest.ends_with(".wr.bytes") {
                io.disk_write_bytes += bytes;
            }
        } else if let Some(rest) = name.strip_prefix("net.") {
            if rest.ends_with(".rx.bytes") {
                io.net_rx_bytes += bytes;
            } else if rest.ends_with(".tx.bytes") {
                io.net_tx_bytes += bytes;
            }
        }
    }
    io
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params(pairs: &[(&str, u64)]) -> HashMap<String, TypedValue> {
        pairs
            .iter()
            .map(|(name, value)| (name.to_string(), TypedValue::ULong(*value)))
            .collect()
    }

    fn host_ip(name: &str, ip: &str) -> Address {
        Address {
            interface: Some(name.to_string()),
            address: ip.to_string(),
            ..Default::default()
        }
    }

    #[test]
    fn arp_fills_only_interfaces_without_a_lease() {
        let leases = vec![
            host_ip("vnet0", "192.168.1.10"),
            host_ip("vnet0", "fd00::10"),
        ];
        let arp = vec![
            host_ip("vnet0", "192.168.1.9"),
            host_ip("vnet1", "192.168.1.22"),
        ];
        let mut expected = leases.clone();
        expected.push(arp[1].clone());
        assert_eq!(merge_host_addresses(Ok(leases), Ok(arp)).unwrap(), expected);
    }

    #[test]
    fn a_failed_host_lookup_keeps_the_other_sources_addresses() {
        let ips = vec![host_ip("vnet0", "192.168.1.10")];
        let failed = || Err(SourceError::Libvirt("unavailable".to_string()));
        assert_eq!(
            merge_host_addresses(failed(), Ok(ips.clone())).unwrap(),
            ips
        );
        assert_eq!(
            merge_host_addresses(Ok(ips.clone()), failed()).unwrap(),
            ips
        );
        assert!(merge_host_addresses(failed(), failed()).is_err());
    }

    #[test]
    fn the_host_addresses_keep_the_names_the_host_gave() {
        let interfaces = vec![virt::domain::Interface {
            name: "vnet0".to_string(),
            hwaddr: "52:54:00:24:19:e4".to_string(),
            naddrs: 2,
            addrs: vec![
                virt::domain::IPAddress {
                    typed: sys::VIR_IP_ADDR_TYPE_IPV4 as i64,
                    addr: "192.168.151.10".to_string(),
                    prefix: 24,
                },
                virt::domain::IPAddress {
                    typed: sys::VIR_IP_ADDR_TYPE_IPV6 as i64,
                    addr: "fd00::10".to_string(),
                    // The ARP table knows no prefix and says 0.
                    prefix: 0,
                },
            ],
        }];

        assert_eq!(
            host_addresses(&interfaces),
            vec![
                Address {
                    interface: Some("vnet0".to_string()),
                    address: "192.168.151.10".to_string(),
                    family: Some(4),
                    prefix: Some(24),
                    kind: "ipv4".to_string(),
                },
                Address {
                    interface: Some("vnet0".to_string()),
                    address: "fd00::10".to_string(),
                    family: Some(6),
                    prefix: None,
                    kind: "ipv6".to_string(),
                },
            ]
        );
    }

    #[test]
    fn block_and_interface_counters_are_summed() {
        let io = io_counters(&params(&[
            ("block.0.rd.bytes", 100),
            ("block.0.wr.bytes", 200),
            ("block.1.rd.bytes", 300),
            ("net.0.rx.bytes", 400),
            ("net.0.tx.bytes", 500),
        ]));

        assert_eq!(io.disk_read_bytes, 400);
        assert_eq!(io.disk_write_bytes, 200);
        assert_eq!(io.net_rx_bytes, 400);
        assert_eq!(io.net_tx_bytes, 500);
    }

    #[test]
    fn other_parameters_are_ignored() {
        let io = io_counters(&params(&[
            ("state.state", 1),
            ("cpu.time", 1234),
            ("block.0.rd.reqs", 5),
            ("net.0.rx.pkts", 7),
        ]));

        assert_eq!(io, IoCounters::default());
    }

    #[test]
    fn the_interfaces_come_with_their_names() {
        let mut params = params(&[
            ("net.0.rx.bytes", 400),
            ("net.0.tx.bytes", 500),
            ("net.1.rx.bytes", 600),
        ]);
        params.insert(
            "net.0.name".to_string(),
            TypedValue::String("vnet0".to_string()),
        );
        let xml = vec![domain_xml::Interface {
            mac: Some("52:54:00:11:22:33".to_string()),
            network: Some("default".to_string()),
            target: Some("vnet0".to_string()),
        }];

        let interfaces = interfaces_of(&params, &xml);

        assert_eq!(interfaces.len(), 2);
        assert_eq!(interfaces[0].name.as_deref(), Some("vnet0"));
        assert_eq!(interfaces[0].mac.as_deref(), Some("52:54:00:11:22:33"));
        assert_eq!(interfaces[0].network.as_deref(), Some("default"));
        assert_eq!(interfaces[0].rx_bytes, 400);
        assert_eq!(interfaces[0].tx_bytes, 500);
        // Without a name in the XML there is no MAC address to show.
        assert_eq!(interfaces[1].name, None);
        assert_eq!(interfaces[1].mac, None);
        assert_eq!(interfaces[1].rx_bytes, 600);
    }

    #[test]
    fn the_disk_sizes_are_in_bytes() {
        let disks = disks_of(&params(&[
            ("block.0.capacity", 8_589_934_592),
            ("block.0.allocation", 2_147_483_648),
            ("block.0.physical", 3_221_225_472),
        ]));

        assert_eq!(disks[0].capacity_bytes, Some(8_589_934_592));
        assert_eq!(disks[0].allocation_bytes, Some(2_147_483_648));
        assert_eq!(disks[0].physical_bytes, Some(3_221_225_472));
    }

    #[test]
    fn the_swap_of_the_guest_is_read() {
        let (memory, _) = memory_of(
            &params(&[
                ("balloon.swap_in", 1024),
                ("balloon.swap_out", 2048),
                ("balloon.major_fault", 7),
            ]),
            4 * 1024 * 1024,
        );

        assert_eq!(memory.swap_in_bytes, Some(1024 * 1024));
        assert_eq!(memory.swap_out_bytes, Some(2048 * 1024));
        assert_eq!(memory.major_faults, Some(7));
    }

    #[test]
    fn the_guest_memory_is_what_the_guest_can_see() {
        // The balloon was inflated above the memory the guest was given, so
        // the used memory is the guest's own memory and not the maximum.
        let (memory, _) = memory_of(
            &params(&[
                ("balloon.current", 4 * 1024 * 1024),
                ("balloon.maximum", 4 * 1024 * 1024),
                ("balloon.available", 2 * 1024 * 1024),
                ("balloon.unused", 1024 * 1024),
            ]),
            4 * 1024 * 1024,
        );

        assert_eq!(memory.used_bytes, Some(1024 * 1024 * 1024));
    }

    #[test]
    fn the_balloon_memory_breakdown_is_read() {
        let (memory, _) = memory_of(
            &params(&[
                ("balloon.available", 4 * 1024 * 1024),
                ("balloon.unused", 1024 * 1024),
                ("balloon.disk_caches", 512 * 1024),
                ("balloon.usable", 3 * 1024 * 1024),
            ]),
            4 * 1024 * 1024,
        );

        assert_eq!(memory.total_bytes, Some(4 * 1024 * 1024 * 1024));
        assert_eq!(memory.free_bytes, Some(1024 * 1024 * 1024));
        assert_eq!(memory.cache_bytes, Some(512 * 1024 * 1024));
        assert_eq!(memory.available_bytes, Some(3 * 1024 * 1024 * 1024));
    }

    #[test]
    fn without_the_available_memory_the_maximum_is_used() {
        let (memory, _) = memory_of(
            &params(&[
                ("balloon.maximum", 4 * 1024 * 1024),
                ("balloon.unused", 3 * 1024 * 1024),
            ]),
            4 * 1024 * 1024,
        );

        assert_eq!(memory.used_bytes, Some(1024 * 1024 * 1024));
    }

    #[test]
    fn a_domain_without_a_balloon_has_no_used_memory() {
        let (memory, balloon) = memory_of(&params(&[]), 4 * 1024 * 1024);

        assert_eq!(memory.used_bytes, None);
        assert_eq!(memory.max_bytes, 4 * 1024 * 1024 * 1024);
        assert!(!balloon.present);
        assert!(!balloon.stats_period_set);
    }

    #[test]
    fn a_balloon_without_a_stats_period_knows_the_target_only() {
        let (memory, balloon) = memory_of(
            &params(&[
                ("balloon.current", 2 * 1024 * 1024),
                ("balloon.maximum", 4 * 1024 * 1024),
            ]),
            4 * 1024 * 1024,
        );

        assert_eq!(memory.used_bytes, Some(2 * 1024 * 1024 * 1024));
        assert_eq!(memory.max_bytes, 4 * 1024 * 1024 * 1024);
        assert!(balloon.present);
        assert!(!balloon.stats_period_set);
    }

    #[test]
    fn a_stats_period_knows_what_the_guest_really_uses() {
        let (memory, balloon) = memory_of(
            &params(&[
                ("balloon.current", 4 * 1024 * 1024),
                ("balloon.maximum", 4 * 1024 * 1024),
                ("balloon.unused", 3 * 1024 * 1024),
            ]),
            4 * 1024 * 1024,
        );

        assert_eq!(memory.used_bytes, Some(1024 * 1024 * 1024));
        assert!(balloon.present);
        assert!(balloon.stats_period_set);
    }

    #[test]
    fn an_agent_error_is_reported_without_its_control_characters() {
        let error =
            agent_reply(r#"{"error":{"class":"CommandNotFound","desc":"no\u001b[31mway"}}"#)
                .expect_err("the reply is an error");

        let text = error.to_string();
        assert!(text.contains("no[31mway"), "{text}");
        assert!(!text.contains('\u{1b}'), "{text}");
    }

    #[test]
    fn a_disabled_file_command_says_what_to_allow() {
        let error = agent_reply(
            r#"{"error":{"class":"CommandNotFound","desc":"Command guest-file-open has been disabled: the command is not allowed"}}"#,
        )
        .expect_err("the reply is an error");

        let text = error.to_string();
        assert!(text.contains("guest-file-open disabled"), "{text}");
        assert!(text.contains("allow-rpcs"), "{text}");
    }

    #[test]
    fn a_reply_that_is_not_json_is_reported() {
        assert!(agent_reply("not json").is_err());
    }

    #[test]
    fn a_file_handle_is_read() {
        let reply = serde_json::json!({ "return": 7 });

        assert_eq!(agent_file_handle(&reply).expect("a handle"), 7);
        assert!(agent_file_handle(&serde_json::json!({ "return": -1 })).is_err());
        assert!(agent_file_handle(&serde_json::json!({})).is_err());
    }

    #[test]
    fn a_file_chunk_ends_when_the_read_ends() {
        // The guest agent leaves `eof` out of a full chunk and sets it on the
        // next read, which returns nothing.
        let full = serde_json::json!({
            "return": { "count": 5, "buf-b64": "aGVsbG8=" }
        });
        let last = serde_json::json!({
            "return": { "count": 0, "buf-b64": "", "eof": true }
        });

        assert_eq!(
            agent_file_chunk(&full).expect("a full chunk"),
            (b"hello".to_vec(), false)
        );
        assert_eq!(
            agent_file_chunk(&last).expect("the last chunk"),
            (Vec::new(), true)
        );
    }

    #[test]
    fn a_file_chunk_is_decoded() {
        let reply = serde_json::json!({
            "return": { "count": 5, "buf-b64": "aGVsbG8=", "eof": true }
        });

        let (bytes, eof) = agent_file_chunk(&reply).expect("a chunk");
        assert_eq!(bytes, b"hello");
        assert!(eof);
    }

    #[test]
    fn a_file_chunk_with_the_wrong_count_is_rejected() {
        let reply = serde_json::json!({
            "return": { "count": 4, "buf-b64": "aGVsbG8=", "eof": true }
        });

        assert!(agent_file_chunk(&reply).is_err());
    }
}
