// ABOUTME: Library half of libvirt-top.
// ABOUTME: Holds the CLI definition, the data sources and the sample model.
#![deny(unsafe_code)]

use std::path::PathBuf;

use clap::Parser;

pub mod actions;
pub mod app;
pub mod cgroup;
pub mod config;
pub mod connect;
pub mod containers;
pub mod domain_xml;
pub mod error;
pub mod events;
#[allow(unsafe_code)]
mod ffi;
pub mod format;
pub mod guest;
pub mod history;
pub mod host;
pub mod incident;
pub mod libvirt;
pub mod meminfo;
pub mod model;
pub mod prometheus;
pub mod record;
pub mod sample;
pub mod ui;
pub mod uri;

/// A top-like TUI for libvirt VMs and LXC containers.
#[derive(Debug, Parser)]
#[command(name = "libvirt-top", version, about)]
pub struct Cli {
    /// libvirt connection URI, overriding the configuration file
    ///
    /// Give it more than once to watch several hosts. Without it, the LXC
    /// containers of this host are shown with its VMs.
    #[arg(short = 'c', long = "connect", value_name = "URI", action = clap::ArgAction::Append)]
    pub connect: Vec<String>,

    /// Update interval in milliseconds, overriding the configuration file
    #[arg(
        short = 'd',
        long = "interval",
        value_name = "MS",
        value_parser = clap::value_parser!(u64).range(1..)
    )]
    pub interval: Option<u64>,

    /// Open the connection read-write instead of read-only
    #[arg(long)]
    pub rw: bool,

    /// Read /proc/meminfo through the guest agent when inspecting a VM
    ///
    /// Needs --rw and only works in the TUI. The guest agent has to allow
    /// guest-file-open.
    #[arg(long)]
    pub guest_meminfo: bool,

    /// Sample once, print the result and exit
    #[arg(long)]
    pub once: bool,

    /// Print JSON instead of a table (implies --once)
    #[arg(long)]
    pub json: bool,

    /// Configuration file to read, instead of the one in the XDG config directory
    #[arg(long, value_name = "PATH")]
    pub config: Option<PathBuf>,

    /// Print the sample in the Prometheus text format and exit
    #[arg(long)]
    pub prometheus: bool,

    /// Write the samples of the run to a file
    #[arg(long, value_name = "FILE")]
    pub record: Option<PathBuf>,

    /// Replay the samples of a recording instead of talking to libvirt
    #[arg(long, value_name = "FILE")]
    pub replay: Option<PathBuf>,

    /// Rank VM peaks and sustained memory pressure from a recording, then exit
    #[arg(long, requires = "replay", conflicts_with_all = ["prometheus", "record", "rw", "guest_meminfo"])]
    pub incident_report: bool,

    /// First included millisecond since the sampler started
    #[arg(long, value_name = "MS", requires = "incident_report")]
    pub from_ms: Option<u64>,

    /// Last included millisecond since the sampler started
    #[arg(long, value_name = "MS", requires = "incident_report")]
    pub to_ms: Option<u64>,
}

/// The version reported by `libvirt-top --version`.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

#[cfg(test)]
mod tests {
    use super::{Cli, VERSION};
    use clap::Parser;

    #[test]
    fn version_is_not_empty() {
        assert!(!VERSION.is_empty());
    }

    #[test]
    fn the_config_file_fills_in_the_defaults() {
        let cli = Cli::try_parse_from(["libvirt-top", "--once"]).expect("parse");
        assert!(cli.connect.is_empty());
        assert!(cli.interval.is_none());
        assert!(!cli.rw);
        assert!(!cli.guest_meminfo);
        assert!(cli.once);
        assert!(!cli.json);
        assert!(cli.config.is_none());
    }

    #[test]
    fn connection_and_interval_flags_parse() {
        let cli = Cli::try_parse_from([
            "libvirt-top",
            "-c",
            "test:///default",
            "--json",
            "-d",
            "250",
        ])
        .expect("parse");
        assert_eq!(cli.connect, ["test:///default"]);
        assert_eq!(cli.interval, Some(250));
        assert!(cli.json);
    }

    #[test]
    fn zero_interval_is_rejected() {
        assert!(Cli::try_parse_from(["libvirt-top", "--once", "-d", "0"]).is_err());
    }

    #[test]
    fn the_guest_meminfo_flag_parses() {
        let cli = Cli::try_parse_from(["libvirt-top", "--rw", "--guest-meminfo"]).expect("parse");
        assert!(cli.rw);
        assert!(cli.guest_meminfo);
    }

    #[test]
    fn a_config_path_parses() {
        let cli = Cli::try_parse_from(["libvirt-top", "--config", "/tmp/libvirt-top.toml"])
            .expect("parse");
        assert_eq!(cli.config, Some("/tmp/libvirt-top.toml".into()));
    }
}
