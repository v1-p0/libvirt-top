// ABOUTME: Rankings of VM CPU, swap and memory pressure from recorded samples.
// ABOUTME: Keeps the time and observation count of each measurement and does not contact libvirt.

use std::collections::BTreeMap;
use std::fmt::Write;
use std::ops::RangeInclusive;

use serde::Serialize;

use crate::sample::Sample;

#[derive(Clone, Copy, Debug, Serialize)]
struct Peak {
    at_ms: u64,
    value: f64,
}

#[derive(Default)]
struct Metric {
    peak: Option<Peak>,
    observations: usize,
    sum: f64,
}

impl Metric {
    fn observe(&mut self, value: Option<f64>, at_ms: u64) {
        if let Some(value) = value.filter(|value| value.is_finite()) {
            self.observations += 1;
            self.sum += value;
            if self.peak.is_none_or(|peak| value > peak.value) {
                self.peak = Some(Peak { at_ms, value });
            }
        }
    }

    fn mean(&self) -> Option<f64> {
        (self.observations > 0).then_some(self.sum / self.observations as f64)
    }
}

#[derive(Clone, Copy)]
struct SwapCounters {
    at_ms: u64,
    bytes_in: u64,
    bytes_out: u64,
}

impl SwapCounters {
    fn rate(self, previous: Self) -> Option<f64> {
        let elapsed = self.at_ms.checked_sub(previous.at_ms)?;
        let bytes_in = self.bytes_in.checked_sub(previous.bytes_in)?;
        let bytes_out = self.bytes_out.checked_sub(previous.bytes_out)?;
        (elapsed > 0).then_some((bytes_in as f64 + bytes_out as f64) * 1000.0 / elapsed as f64)
    }
}

#[derive(Default)]
struct Vm<'a> {
    name: &'a str,
    cpu: Metric,
    swap: Metric,
    memory: Metric,
}

#[derive(Serialize)]
struct Row<'a> {
    host: &'a str,
    uuid: &'a str,
    vm: &'a str,
    observations: usize,
    peak: Option<Peak>,
    #[serde(skip_serializing_if = "Option::is_none")]
    mean: Option<f64>,
}

#[derive(Serialize)]
pub struct Report<'a> {
    cpu: Vec<Row<'a>>,
    swap: Vec<Row<'a>>,
    memory: Vec<Row<'a>>,
}

pub fn summarize(samples: &[Sample], interval: RangeInclusive<u64>) -> Report<'_> {
    // Group independently of VM renames and use the most recent name.
    let mut vms: BTreeMap<_, Vm<'_>> = BTreeMap::new();
    // A sample before the interval can supply the baseline for its first swap rate.
    let mut previous_swap = BTreeMap::new();
    let mut samples: Vec<_> = samples
        .iter()
        .filter(|sample| sample.at_ms <= *interval.end())
        .collect();
    samples.sort_by_key(|sample| sample.at_ms);

    for sample in samples {
        let at_ms = sample.at_ms;
        let in_interval = interval.contains(&at_ms);
        for domain in &sample.domains {
            let key = (sample.host.uri.as_str(), domain.uuid.as_str());
            let swap = domain
                .memory
                .swap_in_bytes
                .zip(domain.memory.swap_out_bytes)
                .map(|(bytes_in, bytes_out)| SwapCounters {
                    at_ms,
                    bytes_in,
                    bytes_out,
                });

            let previous = previous_swap.insert(key, swap).flatten();
            if !in_interval {
                continue;
            }
            let vm = vms.entry(key).or_default();
            vm.name = &domain.name;
            vm.cpu.observe(domain.cpu.percent, at_ms);
            vm.memory
                .observe(domain.cgroup.pressure.memory.map(|(some, _)| some), at_ms);
            vm.swap.observe(
                swap.zip(previous)
                    .and_then(|(current, previous)| current.rate(previous)),
                at_ms,
            );
        }
    }

    let rank = |select: for<'a> fn(&'a Vm<'_>) -> &'a Metric, by_mean: bool| {
        let mut rows: Vec<_> = vms
            .iter()
            .map(|(&(host, uuid), vm)| {
                let metric = select(vm);
                Row {
                    host,
                    uuid,
                    vm: vm.name,
                    observations: metric.observations,
                    peak: metric.peak,
                    mean: if by_mean { metric.mean() } else { None },
                }
            })
            .collect();
        let score = |row: &Row| {
            if by_mean {
                row.mean
            } else {
                row.peak.map(|peak| peak.value)
            }
        };
        rows.sort_by(|a, b| match (score(a), score(b)) {
            (Some(a), Some(b)) => b.total_cmp(&a),
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, None) => std::cmp::Ordering::Equal,
        });
        rows
    };
    Report {
        cpu: rank(|vm| &vm.cpu, false),
        swap: rank(|vm| &vm.swap, false),
        memory: rank(|vm| &vm.memory, true),
    }
}

impl Report<'_> {
    pub fn render(&self) -> String {
        if self.cpu.is_empty() {
            return "No VM observations in the selected interval.\n".to_string();
        }
        let mut output = String::new();
        for (title, rows, memory) in [
            ("Peak CPU (%)", &self.cpu, false),
            ("Peak swap rate (B/s)", &self.swap, false),
            ("Mean memory pressure (%)", &self.memory, true),
        ] {
            let _ = writeln!(output, "{title}");
            let _ = writeln!(
                output,
                "HOST\tVM\t{}PEAK\tPEAK AT (ms)\tOBSERVATIONS",
                if memory { "MEAN\t" } else { "" }
            );
            for row in rows {
                let (value, time) = match row.peak {
                    Some(peak) => (format!("{:.2}", peak.value), peak.at_ms.to_string()),
                    None => ("n/a".to_string(), "n/a".to_string()),
                };
                let mean = if memory {
                    row.mean
                        .map_or_else(|| "n/a\t".to_string(), |mean| format!("{mean:.2}\t"))
                } else {
                    String::new()
                };
                let _ = writeln!(
                    output,
                    "{}\t{}\t{mean}{value}\t{time}\t{}",
                    row.host, row.vm, row.observations
                );
            }
            output.push('\n');
        }
        output
    }
}

#[cfg(test)]
mod tests {
    use super::{Metric, SwapCounters};

    #[test]
    fn a_reported_zero_is_an_observation_and_missing_is_not() {
        let mut metric = Metric::default();
        metric.observe(None, 10);
        assert_eq!(metric.observations, 0);
        assert_eq!(metric.mean(), None);
        metric.observe(Some(0.0), 20);
        assert_eq!(metric.observations, 1);
        assert_eq!(metric.mean(), Some(0.0));
        assert_eq!(metric.peak.expect("zero is a peak").at_ms, 20);
    }

    #[test]
    fn a_counter_reset_creates_no_swap_rate() {
        let first = SwapCounters {
            at_ms: 1000,
            bytes_in: 200,
            bytes_out: 50,
        };
        let reset = SwapCounters {
            at_ms: 2000,
            bytes_in: 0,
            bytes_out: 300,
        };
        assert_eq!(reset.rate(first), None);
    }
}
