// ABOUTME: What the host knows about the QEMU process or the container of a domain.
// ABOUTME: It starts from the process, so the cgroup path never has to be guessed.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use crate::sample::{Cgroup, Pressure};

/// The numbers of the cgroup of a container.
///
/// The container has no guest that reports them, so they are read here.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ContainerCgroup {
    /// What is read for a QEMU process too.
    pub cgroup: Cgroup,
    /// The file cache, in bytes.
    pub cache_bytes: Option<u64>,
    /// The memory the kernel can take back, in bytes.
    pub reclaimable_bytes: Option<u64>,
    /// The bytes read from and written to the disks.
    pub io_bytes: Option<(u64, u64)>,
}

/// Reads the cgroup of the QEMU processes and the containers.
#[derive(Debug, Clone)]
pub struct CgroupSource {
    /// Where the process information is.
    proc: PathBuf,
    /// Where the cgroup files are.
    cgroup: PathBuf,
}

impl CgroupSource {
    /// A source that reads the real /proc and /sys.
    pub fn new() -> Self {
        Self {
            proc: PathBuf::from("/proc"),
            cgroup: PathBuf::from("/sys/fs/cgroup"),
        }
    }

    /// A source that reads under other directories, for the tests.
    pub fn under(proc: &Path, cgroup: &Path) -> Self {
        Self {
            proc: proc.to_path_buf(),
            cgroup: cgroup.to_path_buf(),
        }
    }

    /// The cgroups of every QEMU process on the host, by the UUID of the
    /// domain they run.
    ///
    /// The processes are found once, so a host with many VMs does not have to
    /// be scanned again for every one of them.
    pub fn scan(&self) -> HashMap<String, Cgroup> {
        let mut out = HashMap::new();
        for (uuid, pid) in self.find_processes() {
            let Some(path) = cgroup_path(&self.proc, pid) else {
                continue;
            };
            if let Some(cgroup) = self.read_cgroup(&path) {
                out.insert(uuid, cgroup);
            }
        }
        out
    }

    /// The numbers of a container, from the process that runs it.
    ///
    /// libvirt gives a container the PID of its `libvirt_lxc` process as id.
    pub fn container(&self, pid: u32) -> Option<ContainerCgroup> {
        let path = cgroup_path(&self.proc, pid)?;
        let directory = self.cgroup.join(path.trim_start_matches('/'));

        let stat = fs::read_to_string(directory.join("memory.stat")).unwrap_or_default();
        let field = |name| stat_field(&stat, name);
        // The shared memory is counted as file, but it cannot be dropped.
        let cache = field("file").map(|file| file.saturating_sub(field("shmem").unwrap_or(0)));

        Some(ContainerCgroup {
            cgroup: self.read_cgroup(&path)?,
            cache_bytes: cache,
            reclaimable_bytes: cache.map(|cache| cache + field("slab_reclaimable").unwrap_or(0)),
            io_bytes: fs::read_to_string(directory.join("io.stat"))
                .ok()
                .map(|text| self.io_bytes(&text)),
        })
    }

    /// The bytes read and written in an `io.stat` file.
    ///
    /// A mapped device passes its requests on to the disk under it, and both
    /// are in the file, so only the devices at the bottom are counted.
    fn io_bytes(&self, text: &str) -> (u64, u64) {
        let mut read = 0;
        let mut written = 0;
        for line in text.lines() {
            let mut fields = line.split_whitespace();
            if fields.next().is_none_or(|device| self.is_stacked(device)) {
                continue;
            }
            for field in fields {
                if let Some(bytes) = field.strip_prefix("rbytes=") {
                    read += bytes.parse().unwrap_or(0);
                } else if let Some(bytes) = field.strip_prefix("wbytes=") {
                    written += bytes.parse().unwrap_or(0);
                }
            }
        }
        (read, written)
    }

    /// Whether a block device, such as `253:0`, is on top of another one.
    fn is_stacked(&self, device: &str) -> bool {
        // The cgroups are in /sys/fs/cgroup and the devices in /sys/dev/block.
        let slaves = self
            .cgroup
            .join("../../dev/block")
            .join(device)
            .join("slaves");
        fs::read_dir(slaves).is_ok_and(|mut entries| entries.next().is_some())
    }

    /// The QEMU processes on the host, by the UUID of their domain.
    fn find_processes(&self) -> Vec<(String, u32)> {
        let mut out = Vec::new();
        let Ok(entries) = fs::read_dir(&self.proc) else {
            return out;
        };

        for entry in entries.flatten() {
            let Some(pid) = entry
                .file_name()
                .to_str()
                .and_then(|name| name.parse().ok())
            else {
                continue;
            };
            let Ok(command) = fs::read(entry.path().join("cmdline")) else {
                continue;
            };
            if let Some(uuid) = uuid_in(&command) {
                out.push((uuid, pid));
            }
        }

        out
    }

    /// Read the numbers of one cgroup.
    fn read_cgroup(&self, path: &str) -> Option<Cgroup> {
        let directory = self.cgroup.join(path.trim_start_matches('/'));
        let memory = number(&directory.join("memory.current"));
        let swap = number(&directory.join("memory.swap.current"));
        let zswap = number(&directory.join("memory.zswap.current"));

        Some(Cgroup {
            memory_bytes: memory,
            swap_bytes: swap,
            zswap_bytes: zswap,
            pressure: Pressure {
                cpu: pressure(&directory.join("cpu.pressure")),
                memory: pressure(&directory.join("memory.pressure")),
                io: pressure(&directory.join("io.pressure")),
            },
        })
    }
}

impl Default for CgroupSource {
    fn default() -> Self {
        Self::new()
    }
}

/// The UUID in a command line, if there is one.
fn uuid_in(command: &[u8]) -> Option<String> {
    let parts: Vec<&[u8]> = command.split(|byte| *byte == 0).collect();
    let index = parts.iter().position(|part| *part == b"-uuid")?;
    let uuid = String::from_utf8_lossy(parts.get(index + 1)?).into_owned();
    // A UUID is 36 characters with four dashes, which keeps other processes
    // from matching.
    (uuid.len() == 36 && uuid.matches('-').count() == 4).then_some(uuid)
}

/// The cgroup path of the domain that a process runs.
///
/// libvirt puts a QEMU process in `libvirt/emulator` below the cgroup of the
/// domain, and the process of a container in `libvirt`. The memory files are only in the cgroup of the domain, and only
/// its pressure covers the vCPUs too.
fn cgroup_path(proc: &Path, pid: u32) -> Option<String> {
    let text = fs::read_to_string(proc.join(pid.to_string()).join("cgroup")).ok()?;
    for line in text.lines() {
        // "0::/machine.slice/..." is the cgroup v2 line.
        if let Some(path) = line.strip_prefix("0::") {
            let path = path.trim();
            return Some(
                path.strip_suffix("/libvirt/emulator")
                    .or_else(|| path.strip_suffix("/libvirt"))
                    .unwrap_or(path)
                    .to_string(),
            );
        }
    }
    None
}

/// The number of a field in a `memory.stat` file.
fn stat_field(text: &str, name: &str) -> Option<u64> {
    text.lines().find_map(|line| {
        let (field, value) = line.split_once(' ')?;
        (field == name).then(|| value.trim().parse().ok())?
    })
}

/// The number in a file, if there is one.
fn number(path: &Path) -> Option<u64> {
    let text = fs::read_to_string(path).ok()?;
    text.trim().parse().ok()
}

/// The pressure of one resource, from its pressure file.
fn pressure(path: &Path) -> Option<(f64, f64)> {
    let text = fs::read_to_string(path).ok()?;
    let (some, full) = parse_pressure(&text);
    Some((some, full))
}

/// The average pressure of the last ten seconds, for "some" and "full".
pub fn parse_pressure(text: &str) -> (f64, f64) {
    let mut some = 0.0;
    let mut full = 0.0;

    for line in text.lines() {
        let Some((kind, rest)) = line.split_once(' ') else {
            continue;
        };
        let Some(avg10) = rest
            .split_whitespace()
            .find_map(|field| field.strip_prefix("avg10="))
        else {
            continue;
        };
        let Ok(value) = avg10.parse::<f64>() else {
            continue;
        };
        match kind {
            "some" => some = value,
            "full" => full = value,
            _ => {}
        }
    }

    (some, full)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    /// A fake /proc and /sys with one QEMU process.
    fn fake_root(name: &str) -> (PathBuf, PathBuf) {
        let root =
            std::env::temp_dir().join(format!("libvirt-top-cgroup-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let proc = root.join("proc");
        let cgroup = root.join("sys/fs/cgroup");
        fs::create_dir_all(proc.join("1234")).expect("create proc");
        fs::create_dir_all(&cgroup).expect("create cgroup");

        let command =
            "-name\u{0}guest=web-01\u{0}-uuid\u{0}6695eb01-f6a4-8304-79aa-97f2502e193f\u{0}";
        fs::write(proc.join("1234/cmdline"), command.as_bytes()).expect("write cmdline");
        fs::write(
            proc.join("1234/cgroup"),
            "0::/machine.slice/machine-qemu\\x2d1\\x2dweb-01.scope\n",
        )
        .expect("write cgroup");

        let scope = cgroup.join("machine.slice/machine-qemu\\x2d1\\x2dweb-01.scope");
        fs::create_dir_all(&scope).expect("create the scope");
        fs::write(scope.join("memory.current"), "2147483648\n").expect("write memory");
        fs::write(scope.join("memory.swap.current"), "1048576\n").expect("write swap");
        fs::write(scope.join("memory.zswap.current"), "0\n").expect("write zswap");
        fs::write(
            scope.join("cpu.pressure"),
            "some avg10=1.50 avg60=0.20 avg300=0.00 total=42\nfull avg10=0.50 avg60=0.10 avg300=0.00 total=21\n",
        )
        .expect("write pressure");

        (proc, cgroup)
    }

    #[test]
    fn the_cgroups_of_all_the_processes_are_found_at_once() {
        let (proc, cgroup) = fake_root("scan");
        let source = CgroupSource::under(&proc, &cgroup);

        let found = source.scan();

        assert_eq!(found.len(), 1);
        let cgroup = found
            .get("6695eb01-f6a4-8304-79aa-97f2502e193f")
            .expect("the cgroup of the domain");
        assert_eq!(cgroup.memory_bytes, Some(2_147_483_648));

        let _ = fs::remove_dir_all(proc.parent().expect("a root"));
    }

    #[test]
    fn a_process_in_the_emulator_cgroup_gets_the_numbers_of_its_scope() {
        let (proc, cgroup) = fake_root("emulator");
        // libvirt runs QEMU in a threaded cgroup below the scope. It has
        // pressure files of its own, but no memory files.
        let scope = "machine.slice/machine-qemu\\x2d1\\x2dweb-01.scope";
        let emulator = cgroup.join(scope).join("libvirt/emulator");
        fs::create_dir_all(&emulator).expect("create the emulator cgroup");
        fs::write(
            emulator.join("cpu.pressure"),
            "some avg10=0.00 avg60=0.00 avg300=0.00 total=0\nfull avg10=0.00 avg60=0.00 avg300=0.00 total=0\n",
        )
        .expect("write the emulator pressure");
        fs::write(
            proc.join("1234/cgroup"),
            format!("0::/{scope}/libvirt/emulator\n"),
        )
        .expect("write cgroup");

        let found = CgroupSource::under(&proc, &cgroup).scan();

        let cgroup = found
            .get("6695eb01-f6a4-8304-79aa-97f2502e193f")
            .expect("the cgroup of the domain");
        assert_eq!(cgroup.memory_bytes, Some(2_147_483_648));
        assert_eq!(cgroup.swap_bytes, Some(1_048_576));
        assert_eq!(cgroup.pressure.cpu, Some((1.5, 0.5)));

        let _ = fs::remove_dir_all(proc.parent().expect("a root"));
    }

    #[test]
    fn a_domain_without_a_process_has_no_cgroup() {
        let (proc, cgroup) = fake_root("missing");
        let source = CgroupSource::under(&proc, &cgroup);

        let found = source.scan();

        assert!(
            !found.contains_key("11111111-1111-1111-1111-111111111111"),
            "{found:?}"
        );

        let _ = fs::remove_dir_all(proc.parent().expect("a root"));
    }

    #[test]
    fn the_pressure_is_read_from_the_file() {
        let (some, full) = parse_pressure(
            "some avg10=2.00 avg60=0.20 avg300=0.00 total=42\nfull avg10=1.00 avg60=0.10 avg300=0.00 total=21\n",
        );

        assert_eq!(some, 2.0);
        assert_eq!(full, 1.0);
    }

    #[test]
    fn a_pressure_file_without_lines_gives_nothing() {
        assert_eq!(parse_pressure(""), (0.0, 0.0));
    }

    /// Add the container process 4321 to a fake root, with its cgroup.
    fn add_container(proc: &Path, cgroup: &Path) {
        let scope = "machine.slice/machine-lxc\\x2d4321\\x2dct\\x2d01.scope";
        fs::create_dir_all(proc.join("4321")).expect("create the process");
        fs::write(proc.join("4321/cgroup"), format!("0::/{scope}/libvirt\n"))
            .expect("write the cgroup of the process");
        let scope = cgroup.join(scope);
        fs::create_dir_all(scope.join("libvirt")).expect("create the scope");
        fs::write(scope.join("memory.current"), "1000\n").expect("write memory");
        fs::write(scope.join("memory.swap.current"), "70\n").expect("write swap");
        fs::write(
            scope.join("memory.stat"),
            "anon 500\nfile 300\nshmem 100\nslab_reclaimable 50\n",
        )
        .expect("write the memory stat");
        fs::write(
            scope.join("io.stat"),
            "259:0 rbytes=10 wbytes=20 rios=1 wios=2 dbytes=0 dios=0\n\
             253:1 rbytes=10 wbytes=20 rios=1 wios=2 dbytes=0 dios=0\n\
             8:0 rbytes=5 wbytes=7 rios=1 wios=2 dbytes=0 dios=0\n",
        )
        .expect("write the io stat");

        // 253:1 is a mapped device on top of 259:0.
        let block = cgroup
            .parent()
            .and_then(Path::parent)
            .expect("the fake /sys")
            .join("dev/block");
        fs::create_dir_all(block.join("259:0/slaves")).expect("create the disk");
        fs::create_dir_all(block.join("253:1/slaves/nvme0n1")).expect("create the mapped disk");
    }

    #[test]
    fn a_container_is_found_by_its_process_and_read_from_its_scope() {
        let (proc, cgroup) = fake_root("container");
        add_container(&proc, &cgroup);

        let found = CgroupSource::under(&proc, &cgroup)
            .container(4321)
            .expect("the cgroup of the container");

        assert_eq!(found.cgroup.memory_bytes, Some(1000));
        assert_eq!(found.cgroup.swap_bytes, Some(70));
        // The shared memory is counted as file, but cannot be reclaimed.
        assert_eq!(found.cache_bytes, Some(200));
        assert_eq!(found.reclaimable_bytes, Some(250));

        let _ = fs::remove_dir_all(proc.parent().expect("a root"));
    }

    #[test]
    fn a_disk_under_a_mapped_device_is_counted_once() {
        let (proc, cgroup) = fake_root("stacked");
        add_container(&proc, &cgroup);

        let found = CgroupSource::under(&proc, &cgroup)
            .container(4321)
            .expect("the cgroup of the container");

        assert_eq!(found.io_bytes, Some((15, 27)));

        let _ = fs::remove_dir_all(proc.parent().expect("a root"));
    }

    #[test]
    fn a_container_without_a_process_has_no_cgroup() {
        let (proc, cgroup) = fake_root("no-container");

        assert_eq!(CgroupSource::under(&proc, &cgroup).container(4321), None);

        let _ = fs::remove_dir_all(proc.parent().expect("a root"));
    }
}
