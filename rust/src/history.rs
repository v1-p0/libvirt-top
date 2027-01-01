// ABOUTME: The history of samples, kept in a ring buffer for the charts.
// ABOUTME: It gives one series per metric, for one domain.

use std::collections::VecDeque;

use crate::sample::{Domain, Sample};

/// How many samples the history keeps by default.
pub const CAPACITY: usize = 120;

/// The metrics the charts can draw.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Metric {
    /// CPU use, as a share of the domain's vCPU capacity.
    CpuPercent,
    /// Memory the guest uses, in bytes.
    MemoryUsed,
    /// Memory the domain may use, in bytes.
    MemoryMax,
    /// Bytes read from the disks, per second.
    DiskRead,
    /// Bytes written to the disks, per second.
    DiskWrite,
    /// Bytes received, per second.
    NetRx,
    /// Bytes sent, per second.
    NetTx,
}

impl Metric {
    /// The value of this metric for a domain, when it is known.
    pub fn value(self, domain: &Domain) -> Option<f64> {
        match self {
            Self::CpuPercent => domain.cpu.percent,
            Self::MemoryUsed => domain.memory.used_bytes.map(|bytes| bytes as f64),
            Self::MemoryMax => Some(domain.memory.max_bytes as f64),
            Self::DiskRead => domain.disk.read_per_s,
            Self::DiskWrite => domain.disk.write_per_s,
            Self::NetRx => domain.net.rx_per_s,
            Self::NetTx => domain.net.tx_per_s,
        }
    }
}

/// The samples of the last few ticks.
#[derive(Debug, Clone)]
pub struct History {
    samples: VecDeque<Sample>,
    capacity: usize,
}

impl History {
    /// A history that keeps `capacity` samples.
    pub fn new(capacity: usize) -> Self {
        Self {
            samples: VecDeque::with_capacity(capacity),
            capacity,
        }
    }

    /// Add a sample, dropping the oldest one when the history is full.
    pub fn push(&mut self, sample: Sample) {
        if self.samples.len() >= self.capacity {
            self.samples.pop_front();
        }
        self.samples.push_back(sample);
    }

    /// How many samples the history holds.
    pub fn len(&self) -> usize {
        self.samples.len()
    }

    /// Whether the history holds no samples.
    pub fn is_empty(&self) -> bool {
        self.samples.is_empty()
    }

    /// The series of one metric for one domain, oldest first.
    ///
    /// The x value is the position of the sample in the history, so a gap
    /// where the domain was gone stays a gap.
    pub fn series(&self, uuid: &str, metric: Metric) -> Vec<(f64, f64)> {
        self.samples
            .iter()
            .enumerate()
            .filter_map(|(index, sample)| {
                let domain = sample.domains.iter().find(|domain| domain.uuid == uuid)?;
                let value = metric.value(domain)?;
                Some((index as f64, value))
            })
            .collect()
    }
}

impl Default for History {
    fn default() -> Self {
        Self::new(CAPACITY)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sample::{Cgroup, Cpu, Disk, DomainKind, DomainState, Memory, Net};

    fn domain(uuid: &str, percent: Option<f64>) -> Domain {
        Domain {
            id: Some(1),
            uuid: uuid.to_string(),
            name: "web".to_string(),
            state: DomainState::Running,
            persistent: true,
            vcpus: 2,
            memory: Memory {
                used_bytes: Some(1024),
                max_bytes: 4096,
                ..Memory::default()
            },
            balloon: crate::sample::Balloon {
                present: true,
                stats_period_set: true,
            },
            kind: DomainKind::Vm,
            os: None,
            agent_connected: None,
            cpu: Cpu {
                time_ns: Some(1),
                percent,
            },
            disk: Disk {
                read_bytes: 0,
                write_bytes: 0,
                read_per_s: Some(1.0),
                write_per_s: Some(2.0),
            },
            net: Net {
                rx_bytes: 0,
                tx_bytes: 0,
                rx_per_s: Some(3.0),
                tx_per_s: Some(4.0),
            },
            disks: Vec::new(),
            interfaces: Vec::new(),
            cgroup: Cgroup::default(),
        }
    }

    fn sample(domains: Vec<Domain>) -> Sample {
        Sample {
            at_ms: 0,
            interval_ms: 1000,
            host: crate::sample::HostInfo {
                uri: "test:///default".to_string(),
                cpus: 16,
                memory_bytes: 1024,
                ..crate::sample::HostInfo::default()
            },
            domains,
            errors: Vec::new(),
        }
    }

    #[test]
    fn a_series_grows_with_every_sample() {
        let mut history = History::new(10);
        history.push(sample(vec![domain("a", Some(10.0))]));
        history.push(sample(vec![domain("a", Some(20.0))]));

        let series = history.series("a", Metric::CpuPercent);

        assert_eq!(series, vec![(0.0, 10.0), (1.0, 20.0)]);
    }

    #[test]
    fn the_oldest_sample_falls_out_of_the_history() {
        let mut history = History::new(2);
        history.push(sample(vec![domain("a", Some(10.0))]));
        history.push(sample(vec![domain("a", Some(20.0))]));
        history.push(sample(vec![domain("a", Some(30.0))]));

        let series = history.series("a", Metric::CpuPercent);

        assert_eq!(history.len(), 2);
        assert_eq!(series, vec![(0.0, 20.0), (1.0, 30.0)]);
    }

    #[test]
    fn a_domain_that_is_gone_leaves_a_gap() {
        let mut history = History::new(10);
        history.push(sample(vec![domain("a", Some(10.0))]));
        history.push(sample(vec![domain("b", Some(20.0))]));
        history.push(sample(vec![domain("a", Some(30.0))]));

        let series = history.series("a", Metric::CpuPercent);

        assert_eq!(series, vec![(0.0, 10.0), (2.0, 30.0)]);
    }

    #[test]
    fn a_metric_without_a_value_leaves_a_gap() {
        let mut history = History::new(10);
        history.push(sample(vec![domain("a", None)]));

        assert!(history.series("a", Metric::CpuPercent).is_empty());
    }
}
