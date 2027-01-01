// ABOUTME: Plain data types for one sampling tick plus the rate maths on them.
// ABOUTME: No libvirt types leak in here, so the model and output stay testable.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::error::SourceError;

/// One tick of data for the whole host.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Sample {
    /// Milliseconds since the sampler started, from a monotonic clock.
    pub at_ms: u64,
    /// Milliseconds between the two ticks the rates were computed from.
    pub interval_ms: u64,
    /// Host totals, not per domain.
    pub host: HostInfo,
    /// Domains, sorted by name.
    pub domains: Vec<Domain>,
    /// Domains that could not be read during this tick.
    pub errors: Vec<SampleError>,
}

/// Host-wide information from the node info call.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct HostInfo {
    /// The redacted connection URI, numbered when redaction would make it ambiguous.
    pub uri: String,
    /// Number of host CPUs.
    pub cpus: u32,
    /// Total host memory in bytes.
    pub memory_bytes: u64,
    /// The memory the host can still hand out, in bytes.
    pub available_bytes: Option<u64>,
    /// The host's own CPU use, as a percentage of all its CPUs.
    pub cpu_percent: Option<f64>,
    /// The memory shared by KSM, in bytes.
    pub ksm_shared_bytes: Option<u64>,
    /// The hugepages the host has.
    pub hugepages_total: Option<u64>,
    /// The hugepages that are free.
    pub hugepages_free: Option<u64>,
    /// The vCPUs the VMs ask for, against the host's CPUs.
    pub vcpu_overcommit: Option<f64>,
    /// The memory the VMs ask for, against the host's memory.
    pub memory_overcommit: Option<f64>,
}

/// One domain's data for a tick.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Domain {
    /// Domain id, absent for a domain that is not running.
    pub id: Option<u32>,
    /// Stable UUID.
    pub uuid: String,
    /// Domain name, unique per connection.
    pub name: String,
    /// Lifecycle state.
    pub state: DomainState,
    /// Whether the domain is defined persistently.
    pub persistent: bool,
    /// Number of virtual CPUs.
    pub vcpus: u32,
    /// Memory in bytes.
    pub memory: Memory,
    /// What the balloon driver reports about the memory.
    pub balloon: Balloon,
    /// Whether it is a VM or a container.
    #[serde(default)]
    pub kind: DomainKind,
    /// The operating system in it, when something tells which one it is.
    #[serde(default)]
    pub os: Option<OsFamily>,
    /// Whether the guest agent channel is connected, when libvirt says.
    pub agent_connected: Option<bool>,
    /// CPU time and rate.
    pub cpu: Cpu,
    /// Disk counters and rates, summed over the domain's disks.
    pub disk: Disk,
    /// Network counters and rates, summed over the domain's interfaces.
    pub net: Net,
    /// The disks of the domain, one per block device.
    pub disks: Vec<DiskStats>,
    /// The interfaces of the domain, one per network device.
    pub interfaces: Vec<InterfaceStats>,
    /// What the host knows about the QEMU process or the container.
    pub cgroup: Cgroup,
}

/// Memory sizes in bytes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct Memory {
    /// Memory the guest uses, when the driver can tell.
    pub used_bytes: Option<u64>,
    /// The memory the guest can see, when the balloon reports it.
    pub total_bytes: Option<u64>,
    /// The memory that is completely unused in the guest.
    pub free_bytes: Option<u64>,
    /// The memory the guest can reclaim from caches.
    pub cache_bytes: Option<u64>,
    /// The memory the guest can give to a new workload.
    pub available_bytes: Option<u64>,
    /// Maximum memory the domain may use.
    pub max_bytes: u64,
    /// The memory the guest has swapped in, in bytes.
    pub swap_in_bytes: Option<u64>,
    /// The memory the guest has swapped out, in bytes.
    pub swap_out_bytes: Option<u64>,
    /// The major faults, which had to come from the disk.
    pub major_faults: Option<u64>,
}

/// What the balloon driver tells us about a domain's memory.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Balloon {
    /// The domain has a balloon device.
    pub present: bool,
    /// A stats period is set, so the detailed numbers are available.
    pub stats_period_set: bool,
}

/// CPU counters and the rate derived from them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Cpu {
    /// Total CPU time in nanoseconds, when libvirt reports it.
    pub time_ns: Option<u64>,
    /// CPU use as a share of the domain's total vCPU capacity.
    pub percent: Option<f64>,
}

/// Disk counters and rates, summed over the domain's disks.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Disk {
    /// Bytes read since the domain started.
    pub read_bytes: u64,
    /// Bytes written since the domain started.
    pub write_bytes: u64,
    /// Read rate in bytes per second.
    pub read_per_s: Option<f64>,
    /// Write rate in bytes per second.
    pub write_per_s: Option<f64>,
}

/// Network counters and rates, summed over the domain's interfaces.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Net {
    /// Bytes received since the domain started.
    pub rx_bytes: u64,
    /// Bytes sent since the domain started.
    pub tx_bytes: u64,
    /// Receive rate in bytes per second.
    pub rx_per_s: Option<f64>,
    /// Send rate in bytes per second.
    pub tx_per_s: Option<f64>,
}

/// One disk of a domain, from the block stats.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DiskStats {
    /// The device name inside the guest, e.g. "vda".
    pub name: String,
    /// Bytes read and written since the domain started.
    pub read_bytes: u64,
    /// Bytes written since the domain started.
    pub write_bytes: u64,
    /// The number of requests, and the time they took in nanoseconds.
    pub read_requests: u64,
    /// The number of write requests.
    pub write_requests: u64,
    /// The time the read requests took in nanoseconds.
    pub read_time_ns: u64,
    /// The time the write requests took in nanoseconds.
    pub write_time_ns: u64,
    /// The average time a read took, in milliseconds.
    pub read_latency_ms: Option<f64>,
    /// The average time a write took, in milliseconds.
    pub write_latency_ms: Option<f64>,
    /// Bytes allocated on the host, when the driver reports it.
    pub allocation_bytes: Option<u64>,
    /// The capacity of the image.
    pub capacity_bytes: Option<u64>,
    /// The real size of the image on the host.
    pub physical_bytes: Option<u64>,
}

/// One interface of a domain, from the network stats.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InterfaceStats {
    /// The device name inside the guest, when the domain XML names it.
    pub name: Option<String>,
    /// The MAC address, when the domain XML has it.
    pub mac: Option<String>,
    /// The network the interface is attached to.
    pub network: Option<String>,
    /// Bytes received and sent since the domain started.
    pub rx_bytes: u64,
    /// Bytes sent since the domain started.
    pub tx_bytes: u64,
    /// Packets received and sent.
    pub rx_packets: u64,
    /// Packets sent.
    pub tx_packets: u64,
    /// Receive errors and drops.
    pub rx_errors: u64,
    /// Send errors.
    pub tx_errors: u64,
    /// Received packets that were dropped.
    pub rx_dropped: u64,
    /// Sent packets that were dropped.
    pub tx_dropped: u64,
}

/// What the host knows about the QEMU process or the container of a domain.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct Cgroup {
    /// The memory the process uses on the host, in bytes.
    pub memory_bytes: Option<u64>,
    /// The memory it has swapped out, in bytes.
    pub swap_bytes: Option<u64>,
    /// The memory the kernel keeps in the zswap, in bytes.
    pub zswap_bytes: Option<u64>,
    /// How much pressure the process is under.
    pub pressure: Pressure,
}

/// The pressure of the resources of a process.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Default)]
pub struct Pressure {
    /// The CPU pressure, "some" and "full".
    pub cpu: Option<(f64, f64)>,
    /// The memory pressure, "some" and "full".
    pub memory: Option<(f64, f64)>,
    /// The I/O pressure, "some" and "full".
    pub io: Option<(f64, f64)>,
}

impl Pressure {
    /// The worst pressure of the three resources, "some" and "full".
    pub fn worst(&self) -> Option<(f64, f64)> {
        let pressures = [self.cpu, self.memory, self.io];
        let mut some = 0.0_f64;
        let mut full = 0.0_f64;
        let mut any = false;
        for (one, two) in pressures.into_iter().flatten() {
            some = some.max(one);
            full = full.max(two);
            any = true;
        }
        any.then_some((some, full))
    }
}

/// Something that went wrong for one domain during a tick.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SampleError {
    /// Domain the error belongs to, when it is known.
    pub domain: Option<String>,
    /// What went wrong.
    pub message: String,
}

/// What a domain is, which decides what libvirt-top can ask it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum DomainKind {
    /// A virtual machine, with a balloon and a guest agent.
    #[default]
    Vm,
    /// An LXC container, whose processes run on the kernel of the host.
    Container,
}

/// The operating system of a domain, as far as its icon tells them apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OsFamily {
    Linux,
    Macos,
    Windows,
}

/// Lifecycle state of a domain, mirroring libvirt's `virDomainState`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DomainState {
    Running,
    Blocked,
    Paused,
    ShuttingDown,
    Shutoff,
    Crashed,
    Suspended,
    Unknown,
}

impl DomainState {
    /// Map a `virDomainState` value to our state.
    pub fn from_libvirt(state: u32) -> Self {
        match state {
            1 => Self::Running,
            2 => Self::Blocked,
            3 => Self::Paused,
            4 => Self::ShuttingDown,
            5 => Self::Shutoff,
            6 => Self::Crashed,
            7 => Self::Suspended,
            _ => Self::Unknown,
        }
    }

    /// Lower-case name used in the table and in JSON.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Blocked => "blocked",
            Self::Paused => "paused",
            Self::ShuttingDown => "shutting_down",
            Self::Shutoff => "shutoff",
            Self::Crashed => "crashed",
            Self::Suspended => "suspended",
            Self::Unknown => "unknown",
        }
    }
}

/// The counters of one domain, used to turn two ticks into rates.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DomainCounters {
    /// UUID, so a domain restart under the same name is detected.
    pub uuid: String,
    /// Domain id, absent while the domain is not running.
    pub id: Option<u32>,
    /// Accumulated CPU time in nanoseconds.
    pub cpu_time_ns: u64,
    /// Bytes read from the domain's disks.
    pub disk_read_bytes: u64,
    /// Bytes written to the domain's disks.
    pub disk_write_bytes: u64,
    /// Bytes received on the domain's interfaces.
    pub net_rx_bytes: u64,
    /// Bytes sent on the domain's interfaces.
    pub net_tx_bytes: u64,
}

/// The rates of one domain, derived from two ticks.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Rates {
    /// CPU use as a share of the domain's total vCPU capacity.
    pub cpu_percent: Option<f64>,
    /// Read rate in bytes per second.
    pub disk_read_per_s: Option<f64>,
    /// Write rate in bytes per second.
    pub disk_write_per_s: Option<f64>,
    /// Receive rate in bytes per second.
    pub net_rx_per_s: Option<f64>,
    /// Send rate in bytes per second.
    pub net_tx_per_s: Option<f64>,
}

/// CPU use as a share of the domain's total vCPU capacity, or `None` when it
/// cannot be trusted.
///
/// Returns `None` when no wall time passed, when the domain restarted (new
/// UUID or id) or when the counter went backwards. The result is clamped to
/// 100 so a broken clock cannot produce nonsense.
pub fn cpu_percent(
    previous: &DomainCounters,
    current: &DomainCounters,
    vcpus: u32,
    elapsed: Duration,
) -> Option<f64> {
    if elapsed.is_zero() || vcpus == 0 {
        return None;
    }
    if previous.uuid != current.uuid || previous.id != current.id {
        return None;
    }
    let delta = current.cpu_time_ns.checked_sub(previous.cpu_time_ns)?;
    let elapsed_ns = elapsed.as_nanos() as f64;
    let percent = delta as f64 / (elapsed_ns * f64::from(vcpus)) * 100.0;
    Some(percent.clamp(0.0, 100.0))
}

/// A counter's rate in bytes per second, or `None` when it cannot be trusted.
pub fn bytes_per_second(previous: u64, current: u64, elapsed: Duration) -> Option<f64> {
    if elapsed.is_zero() {
        return None;
    }
    let delta = current.checked_sub(previous)?;
    Some(delta as f64 / elapsed.as_secs_f64())
}

/// The previous tick's counters, so the next tick can compute rates.
///
/// Domains are keyed by UUID: a name can be reused by a different domain, a
/// UUID cannot.
#[derive(Debug, Default)]
pub struct RateHistory {
    entries: HashMap<String, DomainCounters>,
}

impl RateHistory {
    /// The rates since the last tick, and remember the counters for the next.
    pub fn rate(&mut self, counters: &DomainCounters, vcpus: u32, elapsed: Duration) -> Rates {
        let previous = self.entries.get(&counters.uuid);
        let rates = match previous {
            Some(previous) => Rates {
                cpu_percent: cpu_percent(previous, counters, vcpus, elapsed),
                disk_read_per_s: bytes_per_second(
                    previous.disk_read_bytes,
                    counters.disk_read_bytes,
                    elapsed,
                ),
                disk_write_per_s: bytes_per_second(
                    previous.disk_write_bytes,
                    counters.disk_write_bytes,
                    elapsed,
                ),
                net_rx_per_s: bytes_per_second(
                    previous.net_rx_bytes,
                    counters.net_rx_bytes,
                    elapsed,
                ),
                net_tx_per_s: bytes_per_second(
                    previous.net_tx_bytes,
                    counters.net_tx_bytes,
                    elapsed,
                ),
            },
            None => Rates::default(),
        };
        self.entries.insert(counters.uuid.clone(), counters.clone());
        rates
    }

    /// Forget the domains that are gone, so they cannot be counted twice.
    pub fn prune(&mut self, seen: &HashSet<String>) {
        self.entries.retain(|uuid, _| seen.contains(uuid));
    }
}

/// Keep the domains that were read successfully and report the rest as errors.
pub fn split_results(
    results: Vec<(String, Result<Domain, SourceError>)>,
) -> (Vec<Domain>, Vec<SampleError>) {
    let mut domains = Vec::new();
    let mut errors = Vec::new();
    for (name, result) in results {
        match result {
            Ok(domain) => domains.push(domain),
            Err(error) => errors.push(SampleError {
                domain: Some(name),
                message: error.to_string(),
            }),
        }
    }
    (domains, errors)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn counters(uuid: &str, time_ns: u64) -> DomainCounters {
        DomainCounters {
            uuid: uuid.to_string(),
            id: Some(1),
            cpu_time_ns: time_ns,
            ..DomainCounters::default()
        }
    }

    fn domain(name: &str) -> Domain {
        Domain {
            id: Some(1),
            uuid: format!("uuid-{name}"),
            name: name.to_string(),
            state: DomainState::Running,
            persistent: true,
            vcpus: 2,
            memory: Memory {
                used_bytes: Some(512),
                max_bytes: 1024,
                ..Memory::default()
            },
            balloon: Balloon {
                present: true,
                stats_period_set: true,
            },
            kind: DomainKind::Vm,
            os: None,
            agent_connected: None,
            cpu: Cpu {
                time_ns: Some(1),
                percent: None,
            },
            disk: Disk {
                read_bytes: 0,
                write_bytes: 0,
                read_per_s: None,
                write_per_s: None,
            },
            net: Net {
                rx_bytes: 0,
                tx_bytes: 0,
                rx_per_s: None,
                tx_per_s: None,
            },
            disks: Vec::new(),
            interfaces: Vec::new(),
            cgroup: Cgroup::default(),
        }
    }

    #[test]
    fn percent_is_a_share_of_the_total_vcpu_capacity() {
        // One vCPU busy for half the wall time on a two-vCPU domain.
        let percent = cpu_percent(
            &counters("u", 0),
            &counters("u", 500_000_000),
            2,
            Duration::from_secs(1),
        );
        assert_eq!(percent, Some(25.0));
    }

    #[test]
    fn percent_is_none_without_wall_time() {
        assert_eq!(
            cpu_percent(&counters("u", 0), &counters("u", 1), 2, Duration::ZERO),
            None
        );
    }

    #[test]
    fn percent_is_none_when_the_counter_resets() {
        assert_eq!(
            cpu_percent(
                &counters("u", 9),
                &counters("u", 1),
                2,
                Duration::from_secs(1)
            ),
            None
        );
    }

    #[test]
    fn percent_is_none_when_the_domain_restarts() {
        let mut restarted = counters("u", 10);
        restarted.id = Some(2);
        assert_eq!(
            cpu_percent(&counters("u", 0), &restarted, 2, Duration::from_secs(1)),
            None
        );
    }

    #[test]
    fn percent_is_none_without_vcpus() {
        assert_eq!(
            cpu_percent(
                &counters("u", 0),
                &counters("u", 1),
                0,
                Duration::from_secs(1)
            ),
            None
        );
    }

    #[test]
    fn percent_is_clamped_to_one_hundred() {
        let percent = cpu_percent(
            &counters("u", 0),
            &counters("u", 10_000_000_000),
            1,
            Duration::from_secs(1),
        );
        assert_eq!(percent, Some(100.0));
    }

    #[test]
    fn a_counter_gives_its_rate_per_second() {
        assert_eq!(
            bytes_per_second(1000, 3000, Duration::from_secs(2)),
            Some(1000.0)
        );
    }

    #[test]
    fn a_rate_is_none_without_wall_time() {
        assert_eq!(bytes_per_second(0, 1, Duration::ZERO), None);
    }

    #[test]
    fn a_rate_is_none_when_the_counter_resets() {
        assert_eq!(bytes_per_second(3000, 1000, Duration::from_secs(1)), None);
    }

    #[test]
    fn history_has_no_rate_for_the_first_tick() {
        let mut history = RateHistory::default();
        let rates = history.rate(&counters("u", 0), 2, Duration::from_secs(1));
        assert_eq!(rates.cpu_percent, None);
        assert_eq!(rates.disk_read_per_s, None);
    }

    #[test]
    fn history_computes_the_rates_on_the_next_tick() {
        let mut history = RateHistory::default();
        history.rate(&counters("u", 0), 2, Duration::from_secs(1));

        let mut current = counters("u", 500_000_000);
        current.disk_read_bytes = 2000;
        current.disk_write_bytes = 4000;
        current.net_rx_bytes = 6000;
        current.net_tx_bytes = 8000;

        let rates = history.rate(&current, 2, Duration::from_secs(1));
        assert_eq!(rates.cpu_percent, Some(25.0));
        assert_eq!(rates.disk_read_per_s, Some(2000.0));
        assert_eq!(rates.disk_write_per_s, Some(4000.0));
        assert_eq!(rates.net_rx_per_s, Some(6000.0));
        assert_eq!(rates.net_tx_per_s, Some(8000.0));
    }

    #[test]
    fn history_keeps_domains_apart_by_uuid() {
        let mut history = RateHistory::default();
        history.rate(&counters("one", 0), 2, Duration::from_secs(1));
        let rates = history.rate(&counters("two", 500_000_000), 2, Duration::from_secs(1));
        assert_eq!(rates.cpu_percent, None);
    }

    #[test]
    fn history_forgets_domains_that_are_gone() {
        let mut history = RateHistory::default();
        history.rate(&counters("gone", 0), 2, Duration::from_secs(1));
        history.prune(&HashSet::new());
        let rates = history.rate(&counters("gone", 500_000_000), 2, Duration::from_secs(1));
        assert_eq!(rates.cpu_percent, None);
    }

    #[test]
    fn a_failing_domain_does_not_take_the_tick_down() {
        let results = vec![
            ("good".to_string(), Ok(domain("good"))),
            (
                "bad".to_string(),
                Err(SourceError::Libvirt("no such domain".to_string())),
            ),
        ];

        let (domains, errors) = split_results(results);

        assert_eq!(domains.len(), 1);
        assert_eq!(domains[0].name, "good");
        assert_eq!(errors.len(), 1);
        assert_eq!(errors[0].domain.as_deref(), Some("bad"));
        assert!(errors[0].message.contains("no such domain"));
    }

    #[test]
    fn a_memory_record_without_the_breakdown_still_reads() {
        let memory: Memory = serde_json::from_str(
            r#"{"used_bytes":1024,"max_bytes":2048,"swap_in_bytes":null,"swap_out_bytes":null,"major_faults":null}"#,
        )
        .expect("an old recording");

        assert_eq!(memory.used_bytes, Some(1024));
        assert_eq!(memory.total_bytes, None);
        assert_eq!(memory.free_bytes, None);
        assert_eq!(memory.cache_bytes, None);
        assert_eq!(memory.available_bytes, None);
    }

    #[test]
    fn a_domain_record_without_the_agent_state_still_reads() {
        let mut value = serde_json::to_value(domain("web")).expect("json");
        value
            .as_object_mut()
            .expect("an object")
            .remove("agent_connected");

        let read: Domain = serde_json::from_value(value).expect("an old recording");

        assert_eq!(read.agent_connected, None);
    }

    #[test]
    fn sample_serialises_as_json() {
        let sample = Sample {
            at_ms: 1000,
            interval_ms: 1000,
            host: HostInfo {
                uri: "test:///default".to_string(),
                cpus: 16,
                memory_bytes: 3_221_225_472,
                ..HostInfo::default()
            },
            domains: vec![Domain {
                id: Some(1),
                uuid: "6695eb01-f6a4-8304-79aa-97f2502e193f".to_string(),
                name: "test".to_string(),
                state: DomainState::Running,
                persistent: true,
                vcpus: 2,
                memory: Memory {
                    used_bytes: Some(1_073_741_824),
                    max_bytes: 8_589_934_592,
                    ..Memory::default()
                },
                balloon: Balloon {
                    present: true,
                    stats_period_set: true,
                },
                kind: DomainKind::Vm,
                os: None,
                agent_connected: None,
                cpu: Cpu {
                    time_ns: Some(1_792_414_844_800_000_000),
                    percent: Some(12.5),
                },
                disk: Disk {
                    read_bytes: 1024,
                    write_bytes: 2048,
                    read_per_s: Some(1.0),
                    write_per_s: Some(2.0),
                },
                net: Net {
                    rx_bytes: 4096,
                    tx_bytes: 8192,
                    rx_per_s: Some(3.0),
                    tx_per_s: Some(4.0),
                },
                disks: Vec::new(),
                interfaces: Vec::new(),
                cgroup: Cgroup::default(),
            }],
            errors: vec![SampleError {
                domain: Some("test".to_string()),
                message: "boom".to_string(),
            }],
        };

        insta::assert_json_snapshot!(sample);
    }
}
