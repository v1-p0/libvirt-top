// ABOUTME: Draws the real UI with invented VMs and prints it as an SVG picture, for the README.
// ABOUTME: Usage: see the screenshot target in the Makefile. It opens no window and reads no host.

use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::style::{Color, Modifier};

use libvirt_top::app::App;
use libvirt_top::config::Config;
use libvirt_top::events::{self, Event};
use libvirt_top::guest::Address;
use libvirt_top::sample::{
    Balloon, Cgroup, Cpu, Disk, DiskStats, Domain, DomainKind, DomainState, HostInfo,
    InterfaceStats, Memory, Net, OsFamily, Sample,
};
use libvirt_top::ui;

const COLUMNS: u16 = 160;
const ROWS: u16 = 40;
/// The size of one character in the font, in pixels.
const CELL: (u32, u32) = (12, 26);
const BACKGROUND: &str = "#101519";
const FOREGROUND: &str = "#d5dade";
const URI: &str = "qemu:///system";
const MIB: u64 = 1 << 20;
const GIB: u64 = 1 << 30;

/// An invented VM: name, system, state, vCPUs, CPU percent, used and total GiB, and MiB per second.
type Guest = (&'static str, OsFamily, DomainState, u32, f64, f64, u64, f64);

const GUESTS: [Guest; 7] = [
    (
        "build",
        OsFamily::Linux,
        DomainState::Running,
        8,
        78.0,
        11.2,
        16,
        42.0,
    ),
    (
        "db",
        OsFamily::Linux,
        DomainState::Running,
        4,
        31.0,
        6.1,
        8,
        18.0,
    ),
    (
        "desktop",
        OsFamily::Windows,
        DomainState::Running,
        4,
        12.0,
        5.4,
        8,
        2.5,
    ),
    (
        "git",
        OsFamily::Linux,
        DomainState::Running,
        2,
        6.0,
        1.3,
        4,
        2.7,
    ),
    (
        "metrics",
        OsFamily::Linux,
        DomainState::Running,
        2,
        9.0,
        2.2,
        4,
        3.4,
    ),
    (
        "web",
        OsFamily::Linux,
        DomainState::Running,
        2,
        22.0,
        1.7,
        4,
        6.0,
    ),
    (
        "runner",
        OsFamily::Linux,
        DomainState::Shutoff,
        4,
        0.0,
        0.0,
        8,
        0.0,
    ),
];

fn main() {
    let mut app = App::new(false);
    for tick in 0..120 {
        app.apply_sample(sample(tick));
    }
    let now = events::now_ms();
    for (domain, kind, detail, age_ms) in [
        ("runner", "stopped", "shutdown", 95_000),
        ("web", "started", "booted", 48_000),
        ("build", "resumed", "unpaused", 12_000),
    ] {
        app.apply_event(Event {
            host: URI.to_string(),
            domain: domain.to_string(),
            kind: kind.to_string(),
            detail: Some(detail.to_string()),
            at_ms: now - age_ms,
        });
    }
    app.events_visible = true;
    for (index, guest) in GUESTS.iter().enumerate() {
        app.show_addresses(URI, guest.0, uuid(guest.0), vec![address(index)]);
    }

    let mut terminal = Terminal::new(TestBackend::new(COLUMNS, ROWS)).expect("a test terminal");
    // The first frame tells the app how many VMs fit on the screen.
    for _ in 0..2 {
        terminal
            .draw(|frame| ui::draw(frame, &mut app, &Config::default()))
            .expect("the test terminal draws");
    }
    println!("{}", svg(&terminal));
}

fn uuid(name: &str) -> String {
    format!("uuid-{name}")
}

/// An address from the range that RFC 5737 keeps for documentation.
fn address(index: usize) -> Address {
    Address {
        interface: Some("eth0".to_string()),
        address: format!("192.0.2.{}", 10 + index),
        prefix: Some(24),
        family: Some(4),
        kind: "ipv4".to_string(),
    }
}

/// The host at one tick. The waves give the charts a shape.
fn sample(tick: u32) -> Sample {
    Sample {
        at_ms: u64::from(tick) * 1000,
        interval_ms: 1000,
        host: HostInfo {
            uri: URI.to_string(),
            cpus: 32,
            memory_bytes: 64 * GIB,
            available_bytes: Some(29 * GIB),
            cpu_percent: Some(34.0),
            vcpu_overcommit: Some(0.69),
            memory_overcommit: Some(0.69),
            ..HostInfo::default()
        },
        domains: GUESTS
            .iter()
            .enumerate()
            .map(|(index, guest)| domain(index, guest, tick))
            .collect(),
        errors: Vec::new(),
    }
}

#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss
)]
fn domain(index: usize, guest: &Guest, tick: u32) -> Domain {
    let &(name, os, state, vcpus, percent, used, total, traffic) = guest;
    let running = state == DomainState::Running;
    let phase = f64::from(tick) / 9.0 + index as f64;
    let wave = 1.0 + 0.16 * phase.sin() + 0.09 * (phase * 2.7).cos();
    let used = (used * GIB as f64 * (1.0 + 0.04 * (phase / 2.0).sin())) as u64;
    let rate = |share: f64| running.then_some(traffic * MIB as f64 * wave * share);
    let size = |bytes: u64| running.then_some(bytes);
    let total = total * GIB;
    let number = index as u64 + 1;
    Domain {
        id: running.then_some(index as u32 + 1),
        uuid: uuid(name),
        name: name.to_string(),
        state,
        persistent: true,
        vcpus,
        memory: Memory {
            used_bytes: size(used),
            total_bytes: size(total),
            free_bytes: size((total - used) / 3),
            cache_bytes: size((total - used) / 2),
            available_bytes: size(total - used),
            max_bytes: total,
            ..Memory::default()
        },
        balloon: Balloon {
            present: true,
            stats_period_set: true,
        },
        kind: DomainKind::Vm,
        os: Some(os),
        agent_connected: Some(running),
        cpu: Cpu {
            time_ns: size(number * 9_000_000_000_000),
            percent: running.then_some((percent * wave).min(100.0)),
        },
        disk: Disk {
            read_bytes: number * 40 * GIB,
            write_bytes: number * 25 * GIB,
            read_per_s: rate(0.6),
            write_per_s: rate(1.0),
        },
        net: Net {
            rx_bytes: number * 12 * GIB,
            tx_bytes: number * 4 * GIB,
            rx_per_s: rate(0.4),
            tx_per_s: rate(0.15),
        },
        cgroup: Cgroup::default(),
        disks: vec![DiskStats {
            name: "vda".to_string(),
            read_bytes: number * 40 * GIB,
            write_bytes: number * 25 * GIB,
            read_requests: 910_000,
            write_requests: 640_000,
            read_time_ns: 400_000_000_000,
            write_time_ns: 700_000_000_000,
            read_latency_ms: Some(0.4),
            write_latency_ms: Some(1.1),
            allocation_bytes: Some(38 * GIB),
            capacity_bytes: Some(80 * GIB),
            physical_bytes: Some(38 * GIB),
        }],
        interfaces: vec![InterfaceStats {
            name: Some(format!("vnet{index}")),
            mac: Some(format!("52:54:00:00:00:{number:02x}")),
            network: Some("default".to_string()),
            rx_bytes: number * 12 * GIB,
            tx_bytes: number * 4 * GIB,
            rx_packets: 8_000_000,
            tx_packets: 3_000_000,
            rx_errors: 0,
            tx_errors: 0,
            rx_dropped: 0,
            tx_dropped: 0,
        }],
    }
}

/// The screen as a picture. Each character has its own position, so the columns stay straight.
fn svg(terminal: &Terminal<TestBackend>) -> String {
    let (width, height) = CELL;
    let border = width * 2;
    let mut shapes = String::new();
    let buffer = terminal.backend().buffer();
    for row in 0..ROWS {
        for column in 0..COLUMNS {
            let cell = &buffer[(column, row)];
            let (mut ink, mut paper) = (colour(cell.fg, FOREGROUND), colour(cell.bg, BACKGROUND));
            if cell.modifier.contains(Modifier::REVERSED) {
                (ink, paper) = (paper, ink);
            }
            let (x, y) = (
                border + u32::from(column) * width,
                border + u32::from(row) * height,
            );
            if paper != BACKGROUND {
                shapes += &format!(
                    r#"<rect x="{x}" y="{y}" width="{width}" height="{height}" fill="{paper}"/>"#
                );
            }
            let text = cell.symbol();
            if !text.trim().is_empty() {
                let text = text
                    .replace('&', "&amp;")
                    .replace('<', "&lt;")
                    .replace('>', "&gt;");
                let weight = if cell.modifier.contains(Modifier::BOLD) {
                    r#" font-weight="bold""#
                } else {
                    ""
                };
                shapes += &format!(
                    r#"<text x="{x}" y="{}" fill="{ink}"{weight}>{text}</text>"#,
                    y + 20
                );
            }
        }
    }
    let (total_width, total_height) = (
        u32::from(COLUMNS) * width + 2 * border,
        u32::from(ROWS) * height + 2 * border,
    );
    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{total_width}" height="{total_height}" shape-rendering="crispEdges" font-family="JetBrainsMono Nerd Font Mono" font-size="20"><rect width="100%" height="100%" rx="16" fill="{BACKGROUND}"/>{shapes}</svg>"#
    )
}

/// The colour of a terminal with a dark theme.
fn colour(colour: Color, default: &str) -> String {
    match colour {
        Color::Black => "#101519",
        Color::Red => "#e5534b",
        Color::Green => "#57ab5a",
        Color::Yellow => "#d9a03c",
        Color::Blue => "#539bf5",
        Color::Magenta => "#b083f0",
        Color::Cyan => "#43a596",
        Color::Gray => "#adb5bd",
        Color::DarkGray => "#6c757d",
        Color::LightRed => "#ff7b72",
        Color::LightGreen => "#7ee787",
        Color::LightYellow => "#f2cc60",
        Color::LightBlue => "#79c0ff",
        Color::LightMagenta => "#d2a8ff",
        Color::LightCyan => "#7fe0d2",
        Color::White => "#f0f4f8",
        Color::Rgb(red, green, blue) => return format!("#{red:02x}{green:02x}{blue:02x}"),
        _ => default,
    }
    .to_string()
}
