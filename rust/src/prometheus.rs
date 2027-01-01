// ABOUTME: The Prometheus text format of one or more samples.
// ABOUTME: Every metric family is written once, with all its samples.

use std::fmt::Write;

use crate::sample::{DomainKind, Sample};

/// One metric family: its name, its help, its type and its samples.
struct Family {
    /// The name of the metric.
    name: &'static str,
    /// What the metric means.
    help: &'static str,
    /// Whether it is a gauge or a counter.
    kind: &'static str,
    /// The labels and the value of every sample.
    values: Vec<(String, f64)>,
}

impl Family {
    /// A family without any samples.
    fn new(name: &'static str, help: &'static str, kind: &'static str) -> Self {
        Self {
            name,
            help,
            kind,
            values: Vec::new(),
        }
    }

    /// Add one sample to the family.
    fn add(&mut self, labels: String, value: f64) {
        self.values.push((labels, value));
    }
}

/// Render samples in the Prometheus text format.
///
/// A metric family is written with its help and its type once, and then every
/// sample of it, so the output stays valid with more than one host or domain.
pub fn render(samples: &[Sample]) -> String {
    let mut out = String::new();

    for family in families(samples) {
        let _ = writeln!(out, "# HELP {} {}", family.name, family.help);
        let _ = writeln!(out, "# TYPE {} {}", family.name, family.kind);
        for (labels, value) in family.values {
            let _ = writeln!(out, "{}{{{labels}}} {value}", family.name);
        }
    }

    out
}

/// Every metric family of the samples.
fn families(samples: &[Sample]) -> Vec<Family> {
    let mut cpus = Family::new(
        "libvirt_top_host_cpus",
        "The number of CPUs of the host.",
        "gauge",
    );
    let mut memory = Family::new(
        "libvirt_top_host_memory_bytes",
        "The memory of the host.",
        "gauge",
    );
    let mut available = Family::new(
        "libvirt_top_host_memory_available_bytes",
        "The memory of the host that is still free.",
        "gauge",
    );
    let mut cpu_percent = Family::new(
        "libvirt_top_host_cpu_percent",
        "The CPU use of the host.",
        "gauge",
    );
    let mut vcpus = Family::new(
        "libvirt_top_domain_vcpus",
        "The number of virtual CPUs of a domain.",
        "gauge",
    );
    let mut memory_total = Family::new(
        "libvirt_top_domain_memory_total_bytes",
        "The memory the guest of a domain can see.",
        "gauge",
    );
    let mut memory_max = Family::new(
        "libvirt_top_domain_memory_max_bytes",
        "The memory a domain may use.",
        "gauge",
    );
    let mut memory_used = Family::new(
        "libvirt_top_domain_memory_used_bytes",
        "The memory the guest of a domain uses.",
        "gauge",
    );
    let mut memory_free = Family::new(
        "libvirt_top_domain_memory_free_bytes",
        "The memory the guest of a domain has completely free.",
        "gauge",
    );
    let mut memory_cache = Family::new(
        "libvirt_top_domain_memory_cache_bytes",
        "The memory the guest of a domain uses for reclaimable caches.",
        "gauge",
    );
    let mut memory_available = Family::new(
        "libvirt_top_domain_memory_available_bytes",
        "The memory the guest of a domain can give to a new workload.",
        "gauge",
    );
    let mut qemu_swap = Family::new(
        "libvirt_top_domain_qemu_swap_bytes",
        "The memory of a domain's QEMU process that the host has swapped out.",
        "gauge",
    );
    let mut container_swap = Family::new(
        "libvirt_top_domain_container_swap_bytes",
        "The memory of a container that the host has swapped out.",
        "gauge",
    );
    let mut guest_swap_in = Family::new(
        "libvirt_top_domain_guest_swap_in_bytes_total",
        "The bytes the guest of a domain has swapped in.",
        "counter",
    );
    let mut guest_swap_out = Family::new(
        "libvirt_top_domain_guest_swap_out_bytes_total",
        "The bytes the guest of a domain has swapped out.",
        "counter",
    );
    let mut domain_cpu = Family::new(
        "libvirt_top_domain_cpu_percent",
        "The CPU use of a domain, as a share of its virtual CPUs.",
        "gauge",
    );
    let mut disk_read = Family::new(
        "libvirt_top_domain_disk_read_bytes_total",
        "The bytes read from the disks of a domain.",
        "counter",
    );
    let mut disk_write = Family::new(
        "libvirt_top_domain_disk_write_bytes_total",
        "The bytes written to the disks of a domain.",
        "counter",
    );
    let mut net_rx = Family::new(
        "libvirt_top_domain_net_rx_bytes_total",
        "The bytes received by a domain.",
        "counter",
    );
    let mut net_tx = Family::new(
        "libvirt_top_domain_net_tx_bytes_total",
        "The bytes sent by a domain.",
        "counter",
    );

    for sample in samples {
        let host = host_labels(sample);
        cpus.add(host.clone(), f64::from(sample.host.cpus));
        memory.add(host.clone(), sample.host.memory_bytes as f64);
        if let Some(available_bytes) = sample.host.available_bytes {
            available.add(host.clone(), available_bytes as f64);
        }
        if let Some(percent) = sample.host.cpu_percent {
            cpu_percent.add(host.clone(), percent);
        }

        for domain in &sample.domains {
            let labels = domain_labels(sample, &domain.name);
            vcpus.add(labels.clone(), f64::from(domain.vcpus));
            memory_max.add(labels.clone(), domain.memory.max_bytes as f64);
            if let Some(total) = domain.memory.total_bytes {
                memory_total.add(labels.clone(), total as f64);
            }
            if let Some(used) = domain.memory.used_bytes {
                memory_used.add(labels.clone(), used as f64);
            }
            if let Some(free) = domain.memory.free_bytes {
                memory_free.add(labels.clone(), free as f64);
            }
            if let Some(cache) = domain.memory.cache_bytes {
                memory_cache.add(labels.clone(), cache as f64);
            }
            if let Some(available) = domain.memory.available_bytes {
                memory_available.add(labels.clone(), available as f64);
            }
            if let Some(swap) = domain.cgroup.swap_bytes {
                let family = match domain.kind {
                    DomainKind::Vm => &mut qemu_swap,
                    DomainKind::Container => &mut container_swap,
                };
                family.add(labels.clone(), swap as f64);
            }
            if let Some(swap_in) = domain.memory.swap_in_bytes {
                guest_swap_in.add(labels.clone(), swap_in as f64);
            }
            if let Some(swap_out) = domain.memory.swap_out_bytes {
                guest_swap_out.add(labels.clone(), swap_out as f64);
            }
            if let Some(percent) = domain.cpu.percent {
                domain_cpu.add(labels.clone(), percent);
            }
            disk_read.add(labels.clone(), domain.disk.read_bytes as f64);
            disk_write.add(labels.clone(), domain.disk.write_bytes as f64);
            net_rx.add(labels.clone(), domain.net.rx_bytes as f64);
            net_tx.add(labels, domain.net.tx_bytes as f64);
        }
    }

    vec![
        cpus,
        memory,
        available,
        cpu_percent,
        vcpus,
        memory_total,
        memory_max,
        memory_used,
        memory_free,
        memory_cache,
        memory_available,
        qemu_swap,
        container_swap,
        guest_swap_in,
        guest_swap_out,
        domain_cpu,
        disk_read,
        disk_write,
        net_rx,
        net_tx,
    ]
}

/// The labels of a host.
fn host_labels(sample: &Sample) -> String {
    format!("host=\"{}\"", escape(&sample.host.uri))
}

/// The labels of a domain on a host.
fn domain_labels(sample: &Sample, domain: &str) -> String {
    format!(
        "host=\"{}\",domain=\"{}\"",
        escape(&sample.host.uri),
        escape(domain)
    )
}

/// Escape a label value, the way the Prometheus format wants it.
fn escape(value: &str) -> String {
    value
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sample::{Balloon, Cgroup, Cpu, Disk, Domain, DomainState, HostInfo, Memory, Net};

    fn domain(name: &str) -> Domain {
        Domain {
            id: Some(1),
            uuid: format!("uuid-{name}"),
            name: name.to_string(),
            state: DomainState::Running,
            persistent: true,
            vcpus: 4,
            memory: Memory {
                used_bytes: Some(1_073_741_824),
                max_bytes: 4_294_967_296,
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
                percent: Some(62.5),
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
        }
    }

    fn sample(host: &str, domains: Vec<Domain>) -> Sample {
        Sample {
            at_ms: 1000,
            interval_ms: 1000,
            host: HostInfo {
                uri: host.to_string(),
                cpus: 16,
                memory_bytes: 32_212_254_720,
                available_bytes: Some(8_589_934_592),
                cpu_percent: Some(23.5),
                ksm_shared_bytes: None,
                hugepages_total: None,
                hugepages_free: None,
                vcpu_overcommit: Some(1.5),
                memory_overcommit: Some(2.0),
            },
            domains,
            errors: Vec::new(),
        }
    }

    #[test]
    fn the_host_metrics_are_written() {
        let text = render(&[sample("qemu:///system", vec![domain("web-01")])]);

        assert!(text.contains("# HELP libvirt_top_host_cpus"), "{text}");
        assert!(
            text.contains("# TYPE libvirt_top_host_cpus gauge"),
            "{text}"
        );
        assert!(
            text.contains("libvirt_top_host_cpus{host=\"qemu:///system\"} 16"),
            "{text}"
        );
        assert!(
            text.contains("libvirt_top_host_cpu_percent{host=\"qemu:///system\"} 23.5"),
            "{text}"
        );
    }

    #[test]
    fn the_domain_metrics_carry_the_host_and_the_domain() {
        let text = render(&[sample("qemu:///system", vec![domain("web-01")])]);

        assert!(text.contains(
            "libvirt_top_domain_cpu_percent{host=\"qemu:///system\",domain=\"web-01\"} 62.5"
        ));
        assert!(text.contains(
            "libvirt_top_domain_memory_used_bytes{host=\"qemu:///system\",domain=\"web-01\"} 1073741824"
        ));
        assert!(
            text.contains("libvirt_top_domain_vcpus{host=\"qemu:///system\",domain=\"web-01\"} 4")
        );
    }

    #[test]
    fn the_guest_memory_breakdown_is_written() {
        let mut web = domain("web-01");
        web.memory.total_bytes = Some(4_294_967_296);
        web.memory.free_bytes = Some(1_073_741_824);
        web.memory.cache_bytes = Some(536_870_912);
        web.memory.available_bytes = Some(3_221_225_472);

        let text = render(&[sample("qemu:///system", vec![web])]);

        for (name, value) in [
            ("libvirt_top_domain_memory_total_bytes", 4_294_967_296_u64),
            ("libvirt_top_domain_memory_free_bytes", 1_073_741_824_u64),
            ("libvirt_top_domain_memory_cache_bytes", 536_870_912_u64),
            (
                "libvirt_top_domain_memory_available_bytes",
                3_221_225_472_u64,
            ),
        ] {
            assert!(text.contains(&format!("# TYPE {name} gauge")), "{text}");
            assert!(
                text.contains(&format!(
                    "{name}{{host=\"qemu:///system\",domain=\"web-01\"}} {value}"
                )),
                "{text}"
            );
        }
    }

    #[test]
    fn the_swap_metrics_are_written() {
        let mut web = domain("web-01");
        web.cgroup.swap_bytes = Some(4096);
        web.memory.swap_in_bytes = Some(1024);
        web.memory.swap_out_bytes = Some(2048);

        let text = render(&[sample("qemu:///system", vec![web])]);

        assert!(
            text.contains("# TYPE libvirt_top_domain_qemu_swap_bytes gauge"),
            "{text}"
        );
        assert!(
            text.contains(
                "libvirt_top_domain_qemu_swap_bytes{host=\"qemu:///system\",domain=\"web-01\"} 4096"
            ),
            "{text}"
        );
        assert!(
            text.contains("# TYPE libvirt_top_domain_guest_swap_in_bytes_total counter"),
            "{text}"
        );
        assert!(
            text.contains(
                "libvirt_top_domain_guest_swap_in_bytes_total{host=\"qemu:///system\",domain=\"web-01\"} 1024"
            ),
            "{text}"
        );
        assert!(
            text.contains(
                "libvirt_top_domain_guest_swap_out_bytes_total{host=\"qemu:///system\",domain=\"web-01\"} 2048"
            ),
            "{text}"
        );
    }

    #[test]
    fn a_family_is_written_once_with_all_its_samples() {
        let text = render(&[
            sample("qemu:///system", vec![domain("web-01"), domain("db-02")]),
            sample("qemu+ssh://server/system", vec![domain("web-03")]),
        ]);

        assert_eq!(
            text.matches("# HELP libvirt_top_domain_vcpus").count(),
            1,
            "the family is written more than once: {text}"
        );
        assert_eq!(
            text.matches("# TYPE libvirt_top_domain_vcpus").count(),
            1,
            "the family is written more than once: {text}"
        );
        assert!(
            text.contains("libvirt_top_domain_vcpus{host=\"qemu:///system\",domain=\"web-01\"} 4")
        );
        assert!(
            text.contains("libvirt_top_domain_vcpus{host=\"qemu:///system\",domain=\"db-02\"} 4")
        );
        assert!(text.contains(
            "libvirt_top_domain_vcpus{host=\"qemu+ssh://server/system\",domain=\"web-03\"} 4"
        ));
        // The host metrics are there for every host as well.
        assert_eq!(text.matches("libvirt_top_host_cpus{").count(), 2, "{text}");
    }

    #[test]
    fn a_quote_in_a_label_is_escaped() {
        assert_eq!(escape("a\"b"), "a\\\"b");
        assert_eq!(escape("a\\b"), "a\\\\b");
    }

    #[test]
    fn the_swap_of_a_container_is_not_the_swap_of_a_qemu_process() {
        let mut container = domain("ct-01");
        container.kind = DomainKind::Container;
        container.cgroup.swap_bytes = Some(4096);

        let text = render(&[sample("lxc:///system", vec![container])]);

        assert!(
            text.contains(
                "libvirt_top_domain_container_swap_bytes{host=\"lxc:///system\",domain=\"ct-01\"} 4096"
            ),
            "{text}"
        );
        assert!(
            !text.contains("libvirt_top_domain_qemu_swap_bytes{"),
            "{text}"
        );
    }
}
