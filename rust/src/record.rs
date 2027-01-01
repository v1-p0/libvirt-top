// ABOUTME: Recording the samples of a run, and reading them back.
// ABOUTME: The format is line-delimited JSON with a version in the first line.

use std::fmt;
use std::fs::File;
use std::io::{BufRead, BufReader, BufWriter, Write};
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::sample::Sample;

/// The version of the recording format.
pub const VERSION: u32 = 1;

/// The first line of a recording.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Header {
    /// The version of the format.
    pub version: u32,
    /// The tool that wrote the file.
    pub tool: String,
}

impl Default for Header {
    fn default() -> Self {
        Self {
            version: VERSION,
            tool: "libvirt-top".to_string(),
        }
    }
}

/// Something went wrong with a recording.
#[derive(Debug)]
pub enum RecordError {
    /// The file could not be read or written.
    Io(std::io::Error),
    /// A line of the file is not what it should be.
    Format(String),
}

impl fmt::Display for RecordError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(formatter, "{error}"),
            Self::Format(message) => write!(formatter, "invalid recording: {message}"),
        }
    }
}

impl std::error::Error for RecordError {}

/// Writes the samples of a run to a file.
pub struct Recorder {
    writer: BufWriter<File>,
}

impl Recorder {
    /// Start a recording at an unused path, with the header in it.
    pub fn create(path: &Path) -> Result<Self, RecordError> {
        let file = File::create_new(path).map_err(RecordError::Io)?;
        let mut writer = BufWriter::new(file);
        let header = Header::default();
        writeln!(
            writer,
            "{}",
            serde_json::to_string(&header).unwrap_or_default()
        )
        .map_err(RecordError::Io)?;
        Ok(Self { writer })
    }

    /// Write one sample.
    pub fn write(&mut self, sample: &Sample) -> Result<(), RecordError> {
        let line = serde_json::to_string(sample).map_err(|error| {
            RecordError::Format(format!("a sample could not be written: {error}"))
        })?;
        writeln!(self.writer, "{line}").map_err(RecordError::Io)?;
        self.writer.flush().map_err(RecordError::Io)?;
        Ok(())
    }
}

/// Read the samples of a recording.
pub fn read(path: &Path) -> Result<Vec<Sample>, RecordError> {
    let file = File::open(path).map_err(RecordError::Io)?;
    let mut lines = BufReader::new(file).lines();

    let first = lines
        .next()
        .transpose()
        .map_err(RecordError::Io)?
        .ok_or_else(|| RecordError::Format("the file is empty".to_string()))?;
    let header: Header = serde_json::from_str(&first)
        .map_err(|error| RecordError::Format(format!("no header: {error}")))?;
    if header.version != VERSION {
        return Err(RecordError::Format(format!(
            "the recording is version {}, this libvirt-top reads version {VERSION}",
            header.version
        )));
    }

    let mut samples = Vec::new();
    for (number, line) in lines.enumerate() {
        let line = line.map_err(RecordError::Io)?;
        if line.trim().is_empty() {
            continue;
        }
        let sample = serde_json::from_str(&line).map_err(|error| {
            RecordError::Format(format!("line {} is not a sample: {error}", number + 2))
        })?;
        samples.push(sample);
    }

    Ok(samples)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sample::{
        Balloon, Cgroup, Cpu, Disk, Domain, DomainKind, DomainState, HostInfo, Memory, Net,
    };

    fn sample() -> Sample {
        Sample {
            at_ms: 1000,
            interval_ms: 1000,
            host: HostInfo {
                uri: "test:///default".to_string(),
                cpus: 16,
                memory_bytes: 1024,
                available_bytes: Some(512),
                cpu_percent: Some(10.0),
                ksm_shared_bytes: None,
                hugepages_total: None,
                hugepages_free: None,
                vcpu_overcommit: Some(0.5),
                memory_overcommit: Some(1.0),
            },
            domains: vec![Domain {
                id: Some(1),
                uuid: "uuid-web".to_string(),
                name: "web".to_string(),
                state: DomainState::Running,
                persistent: true,
                vcpus: 2,
                memory: Memory {
                    used_bytes: Some(256),
                    max_bytes: 1024,
                    swap_in_bytes: None,
                    swap_out_bytes: None,
                    major_faults: None,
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
                    percent: Some(50.0),
                },
                disk: Disk {
                    read_bytes: 10,
                    write_bytes: 20,
                    read_per_s: Some(1.0),
                    write_per_s: Some(2.0),
                },
                net: Net {
                    rx_bytes: 30,
                    tx_bytes: 40,
                    rx_per_s: Some(3.0),
                    tx_per_s: Some(4.0),
                },
                disks: Vec::new(),
                interfaces: Vec::new(),
                cgroup: Cgroup::default(),
            }],
            errors: Vec::new(),
        }
    }

    fn temp_path(name: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!("libvirt-top-record-{name}-{}", std::process::id()))
    }

    #[test]
    fn a_recording_refuses_to_replace_an_existing_file() {
        let path = temp_path("already-exists");
        std::fs::write(&path, "existing recording").expect("write fixture");
        let result = Recorder::create(&path);
        let saved = std::fs::read_to_string(&path).expect("read existing recording");
        std::fs::remove_file(&path).expect("remove fixture");

        assert!(
            matches!(result, Err(RecordError::Io(error)) if error.kind() == std::io::ErrorKind::AlreadyExists)
        );
        assert_eq!(saved, "existing recording");
    }

    #[test]
    fn a_recording_reads_back_what_was_written() {
        let path = temp_path("roundtrip");
        let mut recorder = Recorder::create(&path).expect("create");
        recorder.write(&sample()).expect("write");
        recorder.write(&sample()).expect("write");

        let samples = read(&path).expect("read");

        assert_eq!(samples.len(), 2);
        assert_eq!(samples[0].domains[0].name, "web");
        assert_eq!(samples[0].domains[0].cpu.percent, Some(50.0));

        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn the_file_starts_with_the_version() {
        let path = temp_path("version");
        let mut recorder = Recorder::create(&path).expect("create");
        recorder.write(&sample()).expect("write");

        let text = std::fs::read_to_string(&path).expect("read");
        let first = text.lines().next().expect("a first line");

        assert!(first.contains("\"version\":1"), "{first}");

        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn a_recording_of_another_version_is_refused() {
        let path = temp_path("other");
        std::fs::write(&path, "{\"version\":99,\"tool\":\"libvirt-top\"}\n").expect("write");

        let error = read(&path).expect_err("must fail");

        assert!(error.to_string().contains("version 99"), "{error}");

        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn a_file_without_a_header_is_refused() {
        let path = temp_path("noheader");
        std::fs::write(&path, "{}\n").expect("write");

        let error = read(&path).expect_err("must fail");

        assert!(error.to_string().contains("no header"), "{error}");

        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn a_domain_recorded_without_a_kind_is_a_vm() {
        let mut json = serde_json::to_value(sample()).expect("write the sample");
        json["domains"][0]
            .as_object_mut()
            .expect("a domain")
            .remove("kind");

        let sample: Sample = serde_json::from_value(json).expect("read the sample");

        assert_eq!(sample.domains[0].kind, DomainKind::Vm);
    }
}
