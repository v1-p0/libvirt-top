// ABOUTME: What the host itself says about its memory and its CPUs.
// ABOUTME: It reads /proc and /sys, so it works on the host libvirt-top runs on.

use std::fs;
use std::path::{Path, PathBuf};

/// The host's own numbers.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct HostStats {
    /// The memory the host has, in bytes.
    pub memory_bytes: u64,
    /// The memory the host can still hand out, in bytes.
    pub available_bytes: u64,
    /// The host's CPU use since the last sample, as a percentage.
    pub cpu_percent: Option<f64>,
    /// The memory shared by KSM, in bytes.
    pub ksm_shared_bytes: Option<u64>,
    /// The hugepages the host has.
    pub hugepages_total: Option<u64>,
    /// The hugepages that are free.
    pub hugepages_free: Option<u64>,
}

/// The jiffies the host spent in each state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CpuTimes {
    /// The jiffies spent doing something.
    pub busy: u64,
    /// All the jiffies, idle ones included.
    pub total: u64,
}

/// Reads the numbers of the host libvirt-top runs on.
pub struct HostSource {
    root: PathBuf,
    previous_cpu: Option<CpuTimes>,
    page_size: u64,
}

impl HostSource {
    /// A source that reads the real /proc and /sys.
    pub fn new() -> Self {
        Self {
            root: PathBuf::from("/"),
            previous_cpu: None,
            page_size: page_size(),
        }
    }

    /// A source that reads under a directory, for the tests.
    pub fn under(root: &Path) -> Self {
        Self {
            root: root.to_path_buf(),
            previous_cpu: None,
            page_size: DEFAULT_PAGE_SIZE,
        }
    }

    /// Read the host's numbers.
    ///
    /// The CPU use needs two readings, so the first one has none.
    pub fn sample(&mut self) -> HostStats {
        let meminfo = self.read("proc/meminfo").unwrap_or_default();
        let memory = parse_meminfo(&meminfo);

        let cpu = self
            .read("proc/stat")
            .and_then(|stat| parse_cpu_times(&stat))
            .and_then(|current| {
                let percent = self
                    .previous_cpu
                    .and_then(|previous| cpu_percent(previous, current));
                self.previous_cpu = Some(current);
                percent
            });

        HostStats {
            memory_bytes: memory.total_bytes,
            available_bytes: memory.available_bytes,
            cpu_percent: cpu,
            ksm_shared_bytes: self
                .read("sys/kernel/mm/ksm/pages_sharing")
                .and_then(|pages| pages.trim().parse::<u64>().ok())
                .map(|pages| pages * self.page_size),
            hugepages_total: memory.hugepages_total,
            hugepages_free: memory.hugepages_free,
        }
    }

    /// Read a file under the root.
    fn read(&self, path: &str) -> Option<String> {
        fs::read_to_string(self.root.join(path)).ok()
    }
}

impl Default for HostSource {
    fn default() -> Self {
        Self::new()
    }
}

/// The size of a page, when the kernel does not say.
const DEFAULT_PAGE_SIZE: u64 = 4096;

/// The size of a page of memory, in bytes.
///
/// The kernel tells us in /proc/self/smaps, so this is right on a machine
/// with 16 or 64 kilobyte pages as well.
pub fn page_size() -> u64 {
    page_size_from(Path::new("/proc/self/smaps"))
}

/// The page size, from a file of the kernel.
pub fn page_size_from(path: &Path) -> u64 {
    let Ok(text) = fs::read_to_string(path) else {
        return DEFAULT_PAGE_SIZE;
    };
    text.lines()
        .find_map(|line| line.strip_prefix("KernelPageSize:"))
        .and_then(parse_size)
        .unwrap_or(DEFAULT_PAGE_SIZE)
}

/// A size in bytes, from a value like `4 kB`. Without a unit it is in bytes.
fn parse_size(value: &str) -> Option<u64> {
    let mut fields = value.split_whitespace();
    let size: u64 = fields.next()?.parse().ok()?;
    match fields.next() {
        Some("kB") => size.checked_mul(1024),
        Some(_) => None,
        None => Some(size),
    }
}

/// The memory numbers of /proc/meminfo.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct MemInfo {
    /// The memory the host has, in bytes.
    pub total_bytes: u64,
    /// The memory the host can still hand out, in bytes.
    pub available_bytes: u64,
    /// The hugepages the host has.
    pub hugepages_total: Option<u64>,
    /// The hugepages that are free.
    pub hugepages_free: Option<u64>,
}

/// The memory numbers from the text of /proc/meminfo.
pub fn parse_meminfo(text: &str) -> MemInfo {
    let mut info = MemInfo::default();
    let mut hugepages_total = None;
    let mut hugepages_free = None;

    for line in text.lines() {
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let mut parts = value.split_whitespace();
        let Some(number) = parts.next() else {
            continue;
        };
        let Ok(number) = number.parse::<u64>() else {
            continue;
        };
        let unit = parts.next().unwrap_or("");
        let bytes = match unit {
            "kB" => number * 1024,
            _ => number,
        };

        match key.trim() {
            "MemTotal" => info.total_bytes = bytes,
            "MemAvailable" => info.available_bytes = bytes,
            "HugePages_Total" => hugepages_total = Some(number),
            "HugePages_Free" => hugepages_free = Some(number),
            _ => {}
        }
    }

    info.hugepages_total = hugepages_total;
    info.hugepages_free = hugepages_free;
    info
}

/// The CPU times from the first line of /proc/stat.
pub fn parse_cpu_times(text: &str) -> Option<CpuTimes> {
    let line = text.lines().next()?;
    let mut fields = line.split_whitespace();
    if fields.next()? != "cpu" {
        return None;
    }

    let mut times = CpuTimes::default();
    for (index, field) in fields.enumerate() {
        let Ok(value) = field.parse::<u64>() else {
            continue;
        };
        times.total += value;
        // user, nice, system, irq, softirq and steal are work; the rest of
        // the fields are the CPU waiting.
        if matches!(index, 0 | 1 | 2 | 5 | 6 | 7) {
            times.busy += value;
        }
    }

    if times.total == 0 {
        return None;
    }
    Some(times)
}

/// The CPU use between two readings, as a percentage of all the CPUs.
pub fn cpu_percent(previous: CpuTimes, current: CpuTimes) -> Option<f64> {
    let busy = current.busy.checked_sub(previous.busy)?;
    let total = current.total.checked_sub(previous.total)?;
    if total == 0 {
        return None;
    }
    Some((busy as f64 / total as f64 * 100.0).clamp(0.0, 100.0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    /// A fake root with the files the source reads.
    fn fake_root(name: &str) -> PathBuf {
        let root =
            std::env::temp_dir().join(format!("libvirt-top-host-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("proc")).expect("create proc");
        fs::create_dir_all(root.join("sys/kernel/mm/ksm")).expect("create ksm");
        fs::write(
            root.join("proc/meminfo"),
            "MemTotal:       16315416 kB\nMemAvailable:    8131744 kB\nHugePages_Total:       4\nHugePages_Free:          2\n",
        )
        .expect("write meminfo");
        fs::write(
            root.join("proc/stat"),
            "cpu  100 0 50 850 0 0 0 0\ncpu0 1 0 1 1 0 0 0 0\n",
        )
        .expect("write stat");
        fs::write(root.join("sys/kernel/mm/ksm/pages_sharing"), "131072\n").expect("write ksm");
        root
    }

    #[test]
    fn the_host_memory_is_read_from_meminfo() {
        let info = parse_meminfo(
            "MemTotal:       16315416 kB\nMemAvailable:    8131744 kB\nHugePages_Total:       4\nHugePages_Free:          2\n",
        );

        assert_eq!(info.total_bytes, 16_315_416 * 1024);
        assert_eq!(info.available_bytes, 8_131_744 * 1024);
        assert_eq!(info.hugepages_total, Some(4));
        assert_eq!(info.hugepages_free, Some(2));
    }

    #[test]
    fn the_cpu_times_come_from_the_first_line() {
        let times = parse_cpu_times("cpu  100 0 50 850 0 0 0 0\ncpu0 1 0 1 1 0 0 0 0\n").unwrap();

        assert_eq!(times.busy, 150);
        assert_eq!(times.total, 1000);
    }

    #[test]
    fn the_cpu_use_is_the_difference_between_two_readings() {
        let previous = CpuTimes {
            busy: 100,
            total: 1000,
        };
        let current = CpuTimes {
            busy: 200,
            total: 2000,
        };

        assert_eq!(cpu_percent(previous, current), Some(10.0));
    }

    #[test]
    fn a_counter_that_goes_backwards_has_no_rate() {
        let previous = CpuTimes {
            busy: 200,
            total: 2000,
        };
        let current = CpuTimes {
            busy: 100,
            total: 1000,
        };

        assert_eq!(cpu_percent(previous, current), None);
    }

    #[test]
    fn the_page_size_comes_from_the_kernel() {
        let path = std::env::temp_dir().join(format!("libvirt-top-smaps-{}", std::process::id()));
        fs::write(
            &path,
            "00400000-00401000 r--p 00000000 08:02 1234\nKernelPageSize: 16384\nMMUPageSize: 16384\n",
        )
        .expect("write smaps");

        assert_eq!(page_size_from(&path), 16384);

        let _ = fs::remove_file(&path);
    }

    #[test]
    fn the_page_size_is_read_with_the_unit_the_kernel_writes() {
        let path =
            std::env::temp_dir().join(format!("libvirt-top-smaps-unit-{}", std::process::id()));
        fs::write(
            &path,
            "00400000-00401000 r--p 00000000 08:02 1234\nKernelPageSize:       16 kB\nMMUPageSize:          16 kB\n",
        )
        .expect("write smaps");

        assert_eq!(page_size_from(&path), 16384);

        let _ = fs::remove_file(&path);
    }

    #[test]
    fn a_machine_without_the_file_gets_the_usual_page_size() {
        assert_eq!(
            page_size_from(Path::new("/nowhere/at/all/smaps")),
            DEFAULT_PAGE_SIZE
        );
    }

    #[test]
    fn the_host_source_reads_the_files_under_its_root() {
        let root = fake_root("source");
        let mut source = HostSource::under(&root);

        let stats = source.sample();

        assert_eq!(stats.memory_bytes, 16_315_416 * 1024);
        assert_eq!(stats.available_bytes, 8_131_744 * 1024);
        assert_eq!(stats.ksm_shared_bytes, Some(131_072 * DEFAULT_PAGE_SIZE));
        assert_eq!(stats.hugepages_total, Some(4));
        assert_eq!(stats.hugepages_free, Some(2));
        assert_eq!(stats.cpu_percent, None, "the first reading has no rate");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn the_second_reading_has_the_cpu_use() {
        let root = fake_root("twice");
        let mut source = HostSource::under(&root);
        source.sample();
        fs::write(
            root.join("proc/stat"),
            "cpu  300 0 50 1650 0 0 0 0\ncpu0 1 0 1 1 0 0 0 0\n",
        )
        .expect("write stat");

        let stats = source.sample();

        assert_eq!(stats.cpu_percent, Some(20.0));

        let _ = fs::remove_dir_all(&root);
    }
}
