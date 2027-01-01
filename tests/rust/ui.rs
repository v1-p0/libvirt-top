// ABOUTME: Snapshot tests of the TUI layout, drawn through ratatui's test backend.
// ABOUTME: The layout follows oxker: header, VM table, charts and events.

use libvirt_top::actions::Action;
use ratatui::layout::Rect;
use ratatui::style::Color;

use libvirt_top::app::{App, Panel, Popup};
use libvirt_top::config::Config;
use libvirt_top::connect::{Display, Protocol, Target};
use libvirt_top::events::{self, Event};
use libvirt_top::guest::{Address, Filesystem, GuestInfo, Os};
use libvirt_top::meminfo::MemInfo;
use libvirt_top::sample::{
    Balloon, Cgroup, Cpu, Disk, DiskStats, Domain, DomainKind, DomainState, HostInfo,
    InterfaceStats, Memory, Net, OsFamily, Sample,
};
use libvirt_top::ui;

/// The widths the VM list keeps for its first five columns: their headings
/// and the sample's text under them.
fn columns() -> [u16; 5] {
    [6, 13, 7, 5, 6]
}

/// A sample with three domains in different states.
fn sample() -> Sample {
    let mut domains = vec![
        domain("web-01", DomainState::Running, 4, Some(62.5), 2_147_483_648),
        domain("db-02", DomainState::Running, 2, Some(12.0), 536_870_912),
        domain("build-03", DomainState::Paused, 4, None, 1_073_741_824),
    ];
    domains[0].agent_connected = Some(true);
    domains[0].cgroup.swap_bytes = Some(536_870_912);
    domains[0].memory.swap_in_bytes = Some(104_857_600);
    domains[0].memory.swap_out_bytes = Some(209_715_200);
    Sample {
        at_ms: 1000,
        interval_ms: 1000,
        host: HostInfo {
            uri: "qemu:///system".to_string(),
            cpus: 16,
            memory_bytes: 32_212_254_720,
            ..HostInfo::default()
        },
        domains,
        errors: Vec::new(),
    }
}

/// A few ticks of history, so the charts have something to draw.
fn history(count: u32) -> Vec<Sample> {
    (0..count)
        .map(|index| {
            let mut sample = sample();
            for domain in &mut sample.domains {
                if domain.name != "web-01" {
                    continue;
                }
                let wave = f64::from(index) * 7.0;
                domain.cpu.percent = Some(40.0 + wave.rem_euclid(50.0));
                domain.memory.used_bytes = Some(1_000_000_000 + (index as u64) * 100_000_000);
                domain.disk.read_per_s = Some(wave * 1000.0);
                domain.disk.write_per_s = Some(wave * 500.0);
                domain.net.rx_per_s = Some(wave * 250.0);
                domain.net.tx_per_s = Some(wave * 100.0);
            }
            sample
        })
        .collect()
}

/// One domain for the sample.
fn domain(name: &str, state: DomainState, vcpus: u32, percent: Option<f64>, memory: u64) -> Domain {
    Domain {
        id: Some(1),
        uuid: format!("uuid-{name}"),
        name: name.to_string(),
        state,
        persistent: true,
        vcpus,
        memory: Memory {
            used_bytes: Some(memory / 2),
            total_bytes: Some(memory),
            free_bytes: Some(memory / 4),
            cache_bytes: Some(memory / 8),
            available_bytes: Some(memory / 3),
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
            time_ns: Some(1_792_414_844_800_000_000),
            percent,
        },
        disk: Disk {
            read_bytes: 1024,
            write_bytes: 2048,
            read_per_s: Some(1024.0),
            write_per_s: Some(2048.0),
        },
        net: Net {
            rx_bytes: 4096,
            tx_bytes: 8192,
            rx_per_s: Some(4096.0),
            tx_per_s: Some(8192.0),
        },
        cgroup: Cgroup::default(),
        disks: vec![DiskStats {
            name: "vda".to_string(),
            read_bytes: 1024,
            write_bytes: 2048,
            read_requests: 10,
            write_requests: 20,
            read_time_ns: 12_000_000,
            write_time_ns: 40_000_000,
            read_latency_ms: Some(1.2),
            write_latency_ms: Some(2.0),
            allocation_bytes: Some(2_147_483_648),
            capacity_bytes: Some(8_589_934_592),
            physical_bytes: Some(3_221_225_472),
        }],
        interfaces: vec![InterfaceStats {
            name: Some("vnet0".to_string()),
            mac: Some("52:54:00:11:22:33".to_string()),
            network: Some("default".to_string()),
            rx_bytes: 4096,
            tx_bytes: 8192,
            rx_packets: 40,
            tx_packets: 80,
            rx_errors: 0,
            tx_errors: 0,
            rx_dropped: 0,
            tx_dropped: 0,
        }],
    }
}

#[test]
fn the_layout_is_stable() {
    let mut app = App::new(false);
    for sample in history(20) {
        app.apply_sample(sample);
    }

    // The first frame tells the app how many VMs fit on the screen. A screen
    // wide enough for the VM list and the column beside it.
    ui::render_to_string(&mut app, &Config::default(), 160, 40);
    let text = ui::render_to_string(&mut app, &Config::default(), 160, 40);

    insta::assert_snapshot!(text);

    // The devices table of the selected VM keeps its readings whole.
    let devices = ui::panels(
        Rect::new(0, 0, 160, 40),
        app.events_lines(),
        app.events_height,
        1,
        app.devices_rows,
        columns(),
    )
    .devices;
    let start = devices.x as usize;
    let row = text
        .lines()
        .find(|line| {
            let row: String = line.chars().skip(start).collect();
            row.contains("vnet0")
        })
        .expect("the interface is in the devices table");
    let row: String = row.chars().skip(start).collect();
    assert!(
        row.contains("moved 4.0K/8.0K"),
        "the readings of the interface are whole: {row:?}"
    );
}

#[test]
fn the_help_popup_is_stable() {
    let mut app = App::new(false);
    app.apply_sample(sample());
    app.popup = Some(Popup::Help);

    // The first frame tells the app how many VMs fit on the screen.
    ui::render_to_string(&mut app, &Config::default(), 160, 40);
    let text = ui::render_to_string(&mut app, &Config::default(), 160, 40);

    insta::assert_snapshot!(text);
}

#[test]
fn the_events_panel_is_stable() {
    let mut app = App::new(false);
    app.apply_sample(sample());
    app.events_visible = true;

    // The first frame tells the app how many VMs fit on the screen.
    ui::render_to_string(&mut app, &Config::default(), 160, 40);
    let text = ui::render_to_string(&mut app, &Config::default(), 160, 40);

    insta::assert_snapshot!(text);
}

#[test]
fn the_events_panel_shows_the_events() {
    let mut app = App::new(false);
    app.apply_sample(sample());
    let now = events::now_ms();
    app.apply_event(Event {
        host: "qemu:///system".to_string(),
        domain: "web-01".to_string(),
        kind: "started".to_string(),
        detail: Some("booted".to_string()),
        at_ms: now - 5_000,
    });
    app.apply_event(Event {
        host: "qemu:///system".to_string(),
        domain: "db-02".to_string(),
        kind: "stopped".to_string(),
        detail: Some("shutdown".to_string()),
        at_ms: now - 60_000,
    });
    // A long host, domain and kind are cut to their column, so the age stays
    // where it belongs.
    app.apply_event(Event {
        host: "qemu+tcp://very-long-host.example:16509/system".to_string(),
        domain: "a-very-long-domain-name".to_string(),
        kind: "device removal failed".to_string(),
        detail: Some("a-very-long-device-alias".to_string()),
        at_ms: now - 120_000,
    });

    // The first frame tells the app how many VMs fit on the screen.
    ui::render_to_string(&mut app, &Config::default(), 160, 40);
    let text = ui::render_to_string(&mut app, &Config::default(), 160, 40);

    insta::assert_snapshot!(text);
}

#[test]
fn the_events_panel_has_no_status_line_at_the_bottom() {
    let mut app = App::new(false);
    let mut sample = sample();
    // The selected VM has no balloon, which used to be explained on the
    // bottom line.
    sample.domains[0].balloon.present = false;
    app.apply_sample(sample);
    assert!(
        app.memory_hint().is_some(),
        "the VM has a hint worth showing"
    );

    // The first frame tells the app how many VMs fit on the screen.
    ui::render_to_string(&mut app, &Config::default(), 160, 40);
    let text = ui::render_to_string(&mut app, &Config::default(), 160, 40);

    assert!(
        !text.contains("no balloon driver"),
        "the hint line is gone: {text}"
    );
    assert!(
        !text.contains("tab panels  1-8 sort"),
        "the keys line is gone too: {text}"
    );
}

#[test]
fn an_error_event_is_orange_and_the_others_are_not() {
    let mut app = App::new(false);
    app.apply_sample(sample());
    let now = events::now_ms();
    app.apply_event(events::error_event(
        "qemu:///system",
        "web-01",
        "the guest agent refused the command: guest-file-open is disabled",
        now - 1_000,
    ));
    app.apply_event(Event {
        host: "qemu:///system".to_string(),
        domain: "db-02".to_string(),
        kind: "started".to_string(),
        detail: Some("booted".to_string()),
        at_ms: now - 2_000,
    });

    let config = Config::default();
    // The first frame tells the app how many VMs fit on the screen. A screen
    // tall enough to show the events panel, which a short one hides.
    ui::render_to_string(&mut app, &config, 240, 40);
    let text = ui::render_to_string(&mut app, &config, 240, 40);
    assert!(text.contains("the guest agen"), "{text}");

    let orange = config.colors.color("warning");
    let dim = config.colors.color("dim");
    assert_ne!(orange, dim, "the warning colour must differ from dim");
    assert_ne!(
        orange,
        Color::DarkGray,
        "the warning colour is not a fallback"
    );
    // The colour of the reason, which the panel keeps whole: its kind is
    // drawn in the same colour, but a short kind is cut like any other.
    assert_eq!(
        ui::colour_of(&mut app, &config, "the guest agen", 40),
        Some(orange),
        "an error event is drawn in the warning colour"
    );
    assert_eq!(
        ui::colour_of(&mut app, &config, "booted", 40),
        Some(dim),
        "a libvirt event keeps the dim colour"
    );
}

#[test]
fn a_click_in_the_vm_list_selects_the_row_on_the_screen() {
    let mut app = App::new(false);
    let mut many = sample();
    let template = many.domains[0].clone();
    many.domains = (0..20)
        .map(|index| {
            let mut domain = template.clone();
            domain.name = format!("vm-{index:02}");
            domain.uuid = format!("uuid-{index:02}");
            domain
        })
        .collect();
    app.apply_sample(many);
    let panels = ui::panels(
        Rect::new(0, 0, 120, 24),
        app.events_lines(),
        app.events_height,
        3,
        app.devices_rows,
        columns(),
    );
    // The list has more rows than fit, so it scrolls.
    app.select_row(15);
    let offset = app.vm_offset();
    assert!(offset > 0, "the list should have scrolled");

    // The first VM takes the row after the border, the headings and the blank
    // line under them.
    let row = panels.vms.y + 3;
    ui::select_at(&mut app, &panels, row, panels.vms.x + 1);

    assert_eq!(app.panel, Panel::Vms);
    assert_eq!(app.selected, offset);
}

#[test]
fn a_click_on_the_second_line_selects_the_same_vm() {
    let mut app = App::new(false);
    app.apply_sample(sample());
    // Tall enough for a second VM, since a short screen shows one.
    let panels = ui::panels(
        Rect::new(0, 0, 120, 40),
        app.events_lines(),
        app.events_height,
        3,
        app.devices_rows,
        columns(),
    );
    // The first VM starts below the border, the headings and the blank line
    // under them. The selected second one takes the two rows after it.
    app.select_row(1);
    let row = panels.vms.y + 5;

    ui::select_at(&mut app, &panels, row, panels.vms.x + 1);

    assert_eq!(app.panel, Panel::Vms);
    assert_eq!(app.selected, 1);

    // The row after those is the third VM.
    app.popup = None;
    ui::select_at(&mut app, &panels, row + 1, panels.vms.x + 1);
    assert_eq!(app.selected, 2);
}

#[test]
fn the_inspect_popup_is_stable() {
    let mut app = App::new(false);
    app.apply_sample(sample());
    app.popup = Some(Popup::Inspect {
        host: "qemu:///system".to_string(),
        domain: "web-01".to_string(),
        xml: "<domain type='kvm'>\n  <name>web-01</name>\n  <memory unit='KiB'>4194304</memory>\n</domain>".to_string(),
    });

    // The first frame tells the app how many VMs fit on the screen.
    ui::render_to_string(&mut app, &Config::default(), 160, 40);
    let text = ui::render_to_string(&mut app, &Config::default(), 160, 40);

    insta::assert_snapshot!(text);
}

#[test]
fn the_inspect_popup_with_guest_info_is_stable() {
    let mut app = App::new(true);
    app.apply_sample(sample());
    app.popup = Some(Popup::Inspect {
        host: "qemu:///system".to_string(),
        domain: "web-01".to_string(),
        xml: "<domain type='kvm'>\n  <name>web-01</name>\n</domain>".to_string(),
    });
    app.show_guest(
        "qemu:///system",
        "web-01".to_string(),
        GuestInfo {
            filesystems: vec![Filesystem {
                name: "sda1".to_string(),
                mountpoint: "/".to_string(),
                kind: "ext4".to_string(),
                total_bytes: Some(8_589_934_592),
                used_bytes: Some(4_294_967_296),
            }],
            addresses: vec![Address {
                interface: Some("eth0".to_string()),
                address: "192.168.1.10".to_string(),
                family: Some(4),
                prefix: Some(24),
                kind: "ipv4".to_string(),
            }],
            os: Os {
                name: "Debian GNU/Linux".to_string(),
                kernel: "6.1.0".to_string(),
                release: "6.1.0-18-amd64".to_string(),
                version: "12 (bookworm)".to_string(),
                machine: "x86_64".to_string(),
                hostname: "web-01".to_string(),
            },
        },
    );

    // The first frame tells the app how many VMs fit on the screen.
    ui::render_to_string(&mut app, &Config::default(), 160, 40);
    let text = ui::render_to_string(&mut app, &Config::default(), 160, 40);

    insta::assert_snapshot!(text);
}

#[test]
fn the_vm_list_has_no_swap_column() {
    let mut app = App::new(true);
    app.apply_sample(sample());
    let config = Config::default();
    ui::render_to_string(&mut app, &config, 160, 44);
    let text = ui::render_to_string(&mut app, &config, 160, 44);

    assert!(!text.contains("SWAP"), "there is no SWAP column:\n{text}");

    // Sorting by the columns after MEM keeps working, one key each.
    app.on_key(
        ratatui::crossterm::event::KeyEvent::new(
            ratatui::crossterm::event::KeyCode::Char('6'),
            ratatui::crossterm::event::KeyModifiers::NONE,
        ),
        &config,
    );
    assert_eq!(
        app.sort.map(|sort| sort.key),
        Some(libvirt_top::app::SortKey::Disk)
    );
    ui::render_to_string(&mut app, &config, 160, 44);
    let text = ui::render_to_string(&mut app, &config, 160, 44);
    assert!(text.contains("sort DISK R/W"), "{text}");
}

#[test]
fn the_inspect_popup_with_meminfo_is_stable() {
    let mut app = App::new(true);
    app.apply_sample(sample());
    app.popup = Some(Popup::Inspect {
        host: "qemu:///system".to_string(),
        domain: "web-01".to_string(),
        xml: "<domain type='kvm'>\n  <name>web-01</name>\n</domain>".to_string(),
    });
    app.show_meminfo(
        "qemu:///system",
        "uuid-web-01".to_string(),
        "web-01".to_string(),
        MemInfo {
            total_bytes: Some(6_080_123 * 1024),
            free_bytes: Some(1_987_654 * 1024),
            available_bytes: Some(5_033_164 * 1024),
            buffers_bytes: Some(123_456 * 1024),
            cached_bytes: Some(3_210_000 * 1024),
            reclaimable_bytes: Some(234_567 * 1024),
            shared_bytes: Some(3_174 * 1024),
            swap_total_bytes: Some(6_291_456 * 1024),
            swap_free_bytes: Some(6_249_670 * 1024),
        },
    );

    // The first frame tells the app how many VMs fit on the screen.
    ui::render_to_string(&mut app, &Config::default(), 160, 40);
    let text = ui::render_to_string(&mut app, &Config::default(), 160, 40);

    insta::assert_snapshot!(text);
}

#[test]
fn a_full_filesystem_gets_the_warning_style() {
    let mut app = App::new(true);
    app.apply_sample(sample());
    app.popup = Some(Popup::Inspect {
        host: "qemu:///system".to_string(),
        domain: "web-01".to_string(),
        xml: "<domain type='kvm'/>".to_string(),
    });
    app.show_guest(
        "qemu:///system",
        "web-01".to_string(),
        GuestInfo {
            filesystems: vec![Filesystem {
                name: "sda1".to_string(),
                mountpoint: "/".to_string(),
                kind: "ext4".to_string(),
                total_bytes: Some(1_000),
                used_bytes: Some(900),
            }],
            ..GuestInfo::default()
        },
    );

    let config = Config::default();
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(120, 24))
        .expect("build the test terminal");
    terminal
        .draw(|frame| ui::draw(frame, &mut app, &config))
        .expect("draw into the test backend");
    let buffer = terminal.backend().buffer();
    let warning = config.colors.color("paused");

    let mut rows = 0;
    for y in 0..buffer.area.height {
        let text: String = (0..buffer.area.width)
            .map(|x| buffer[(x, y)].symbol())
            .collect();
        if let Some(column) = text.find("900B/1000B") {
            assert_eq!(
                buffer[(column as u16, y)].fg,
                warning,
                "the full filesystem should use the warning colour: {text}"
            );
            rows += 1;
        }
    }
    assert_eq!(rows, 1, "the filesystem line should be on the screen once");
}

#[test]
fn the_popups_and_the_header_show_the_keys_of_the_config() {
    let mut config = Config::default();
    config.keymap.confirm = "o".to_string();
    config.keymap.help = "BackTab".to_string();
    config.keymap.next_panel = "n".to_string();
    config.keymap.previous_panel = "b".to_string();
    config.keymap.grow_events = "+".to_string();
    config.keymap.shrink_events = "_".to_string();
    let mut app = App::new(true);
    app.apply_sample(sample());

    let header = ui::render_to_string(&mut app, &config, 160, 40);
    assert!(header.contains("shift-tab help"), "{header}");

    app.popup = Some(Popup::Help);
    let help = ui::render_to_string(&mut app, &config, 160, 40);
    assert!(
        help.contains("n / b             next / previous panel"),
        "{help}"
    );
    assert!(
        help.contains("_ +               resize the events panel"),
        "{help}"
    );
    assert!(help.contains("1 - 7             sort by column"), "{help}");

    app.popup = Some(Popup::Confirm {
        action: Action::SetStatsPeriod(10),
        host: "qemu:///system".to_string(),
        domain: "web-01".to_string(),
    });
    let confirm = ui::render_to_string(&mut app, &config, 160, 40);
    assert!(confirm.contains("o      run it"), "{confirm}");
}

#[test]
fn the_confirmation_popup_is_stable() {
    let mut app = App::new(true);
    app.apply_sample(sample());
    app.popup = Some(Popup::Confirm {
        action: Action::SetStatsPeriod(10),
        host: "qemu:///system".to_string(),
        domain: "web-01".to_string(),
    });

    // The first frame tells the app how many VMs fit on the screen.
    ui::render_to_string(&mut app, &Config::default(), 160, 40);
    let text = ui::render_to_string(&mut app, &Config::default(), 160, 40);

    insta::assert_snapshot!(text);
}

/// The cell at the first place `needle` appears on the rendered screen.
fn cell_of(
    app: &mut App,
    config: &Config,
    needle: &str,
    height: u16,
) -> (u16, Color, Option<Color>) {
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(200, height))
        .expect("build the test terminal");
    terminal
        .draw(|frame| ui::draw(frame, app, config))
        .expect("draw into the test backend");
    let buffer = terminal.backend().buffer();
    let mut text = String::new();
    for y in 0..buffer.area.height {
        for x in 0..buffer.area.width {
            text.push_str(buffer[(x, y)].symbol());
        }
        text.push('\n');
    }
    for (y, line) in text.lines().enumerate() {
        if let Some(column) = line.find(needle) {
            let cell = &buffer[(column as u16, y as u16)];
            return (y as u16, cell.fg, Some(cell.bg));
        }
    }
    panic!("{needle} is not on the screen:\n{text}");
}

#[test]
fn the_selected_row_is_drawn_in_black_on_a_light_background() {
    let mut app = App::new(false);
    app.apply_sample(sample());
    // The length of the list decides which VMs are on the screen.
    app.visible_rows = 3;
    let config = Config::default();
    let highlight = config.colors.color("highlight");

    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(120, 24))
        .expect("build the test terminal");
    terminal
        .draw(|frame| ui::draw(frame, &mut app, &config))
        .expect("draw into the test backend");
    let buffer = terminal.backend().buffer();
    let text: Vec<String> = (0..buffer.area.height)
        .map(|y| {
            (0..buffer.area.width)
                .map(|x| buffer[(x, y)].symbol())
                .collect()
        })
        .collect();
    // The selected VM is the first one of the list.
    let y = text
        .iter()
        .position(|line| line.contains("> qemu"))
        .expect("the selected VM is on the screen") as u16;
    let cell_of = |needle: &str| {
        let column = text[y as usize]
            .find(needle)
            .unwrap_or_else(|| panic!("{needle} is not in the row: {}", text[y as usize]));
        let cell = &buffer[(column as u16, y)];
        (cell.fg, Some(cell.bg))
    };
    let (name_fg, name_bg) = cell_of("web-01");
    let (state_fg, state_bg) = cell_of("run");
    let (host_fg, host_bg) = cell_of("qemu");

    assert_eq!(
        host_bg,
        Some(highlight),
        "the selected row gets the highlight as its background"
    );
    // One colour for the whole row: the text is black on the light
    // background whatever colour it has elsewhere.
    for (needle, fg) in [("web-01", name_fg), ("run", state_fg), ("qemu", host_fg)] {
        assert_eq!(fg, Color::Black, "{needle} is black on the highlight");
    }
    assert_eq!(name_bg, Some(highlight));
    assert_eq!(state_bg, Some(highlight));
}

#[test]
fn a_selected_row_is_black_on_a_light_background_on_a_dark_terminal() {
    // Black on one of the light colours stays readable. The blue the row
    // used to have is too dark for it.
    let highlight = Config::default().colors.color("highlight");
    assert!(
        matches!(
            highlight,
            Color::Gray
                | Color::White
                | Color::LightBlue
                | Color::LightCyan
                | Color::LightGreen
                | Color::LightMagenta
                | Color::LightRed
                | Color::LightYellow
        ),
        "the black text needs a light background, not {highlight:?}"
    );
}

#[test]
fn the_help_line_of_the_border_stands_out() {
    let mut app = App::new(false);
    app.apply_sample(sample());
    let config = Config::default();

    let (_, fg, _) = cell_of(&mut app, &config, "h help", 24);

    assert_eq!(fg, config.colors.color("header"));
}

#[test]
fn the_events_of_the_selected_vm_stand_out_from_the_others() {
    let mut app = App::new(false);
    app.apply_sample(sample());
    app.events_visible = true;
    let now = events::now_ms();
    for (domain, at_ms) in [("db-02", now - 2_000), ("web-01", now - 1_000)] {
        app.apply_event(Event {
            host: "qemu:///system".to_string(),
            domain: domain.to_string(),
            kind: "started".to_string(),
            detail: Some("booted".to_string()),
            at_ms,
        });
    }
    let config = Config::default();

    // A screen wide enough for the whole of an events row, and tall enough
    // for the events panel.
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(200, 40))
        .expect("build the test terminal");
    terminal
        .draw(|frame| ui::draw(frame, &mut app, &config))
        .expect("draw into the test backend");
    let buffer = terminal.backend().buffer();
    // The widths the draw itself measured: the list columns are not known
    // until its rows are drawn.
    let events = ui::panels(
        Rect::new(0, 0, 200, 40),
        app.events_lines(),
        app.events_height,
        3,
        app.devices_rows,
        app.list_widths,
    )
    .events;
    // The rows of the panel as the terminal shows them, which the buffer
    // holds one cell to a symbol, box or not.
    let screen: Vec<String> = (0..buffer.area.height)
        .map(|y| {
            (0..buffer.area.width)
                .map(|x| buffer[(x, y)].symbol())
                .collect::<String>()
        })
        .collect();
    let line = |y: u16| screen[y as usize].clone();
    let fg_of = |needle: &str| {
        let in_panel = |y: u16| line(y).chars().skip(events.x as usize).collect::<String>();
        let y = (events.y..events.y + events.height)
            .find(|y| in_panel(*y).contains(needle))
            .unwrap_or_else(|| panic!("{needle} is not in the events panel"));
        // The panel's own columns, since the VM list may hold the same text.
        let row: Vec<char> = line(y).chars().skip(events.x as usize).collect();
        let text: String = row.iter().collect();
        let at = text.find(needle).expect("the needle is on the line");
        let column = row[..at].iter().collect::<String>().chars().count() + events.x as usize;
        buffer[(column as u16, y)].fg
    };

    // The row of a VM is found by the domain of its event, in the order the
    // panel lists them: the selected VM first, then the other one.
    let selected = app.visible_domains()[app.selected].domain.name.clone();
    let other = app
        .visible_domains()
        .iter()
        .map(|entry| entry.domain.name.clone())
        .find(|name| *name != selected)
        .expect("a second VM is on the screen");
    // The column of the names is cut to its heading, which is also the
    // shortest name, so a name is found by its first four letters.
    let head = |name: &str| -> String { name.chars().take(4).collect() };
    assert_eq!(fg_of(&head(&selected)), config.colors.color("header"));
    assert_eq!(fg_of(&head(&other)), config.colors.color("dim"));
}

#[test]
fn the_values_of_the_vm_list_are_coloured_by_what_they_show() {
    let mut app = App::new(false);
    app.apply_sample(sample());
    let config = Config::default();

    // A tall, wide screen, since a short one shows a single VM and a narrow
    // one cuts the columns: the first frame tells the app how many VMs fit.
    ui::render_to_string(&mut app, &config, 160, 40);
    let text = ui::render_to_string(&mut app, &config, 160, 40);
    assert!(text.contains("running"), "{text}");
    // The selected row is web-01; the paused VM below it is not.
    assert_eq!(
        ui::colour_of(&mut app, &config, "paused", 40),
        Some(config.colors.color("paused"))
    );
    assert_eq!(
        ui::colour_of(&mut app, &config, "build-03", 40),
        Some(config.colors.color("name"))
    );
}

#[test]
fn the_charts_have_a_border_that_matches_the_others() {
    let mut app = App::new(false);
    for sample in history(8) {
        app.apply_sample(sample);
    }
    let config = Config::default();
    ui::render_to_string(&mut app, &config, 120, 24);
    // The first frame tells the app how many VMs fit on the screen.
    // The first frame tells the app how many VMs fit on the screen.
    ui::render_to_string(&mut app, &config, 160, 44);
    let text = ui::render_to_string(&mut app, &config, 160, 44);
    assert!(text.contains("cpu % of web-01"), "{text}");

    let (_, fg, _) = cell_of(&mut app, &config, "╭ cpu %", 24);
    assert_eq!(fg, config.colors.color("dim"));
}

#[test]
fn the_columns_line_up_on_a_narrow_screen() {
    let mut app = App::new(false);
    app.apply_sample(sample());
    let config = Config::default();
    // Tall enough for a second VM, which a short screen does not show.
    let first = ui::render_to_string(&mut app, &config, 100, 40);
    let text = ui::render_to_string(&mut app, &config, 100, 40);
    assert_eq!(first, text, "the screen is the same on every frame");

    // The columns are found in characters, since the border takes three
    // bytes of a cell.
    let column = |line: &str, needle: &str| -> usize {
        let at = line
            .find(needle)
            .unwrap_or_else(|| panic!("{needle} is not on the line: {line}"));
        line[..at].chars().count()
    };
    let skip = |line: &str, column: usize| -> String { line.chars().skip(column).collect() };

    // The list starts at the left of the screen, so its columns are found by
    // where they start in the row. The table is narrower than the columns
    // ask for here, so it takes cells from every one of them and the text is
    // cut to what it keeps.
    let heading = text
        .lines()
        .find(|line| line.contains(" HOST"))
        .unwrap_or_else(|| panic!("the headings are on the screen:\n{text}"));
    // The selected first row starts with the mark, which comes before the
    // cell of the host: its host is found past the mark.
    let first_row = text
        .lines()
        .find(|line| line.contains("> qemu"))
        .unwrap_or_else(|| panic!("the first VM is on the screen:\n{text}"));
    let second_row = text
        .lines()
        .find(|line| line.contains("db-"))
        .unwrap_or_else(|| panic!("the second VM is on the screen:\n{text}"));

    // Every row starts its host in the same column, under the heading.
    assert_eq!(
        column(heading, "HOST"),
        column(first_row, "qemu"),
        "the host sits under its heading:\n{heading}\n{first_row}"
    );
    // Every host starts in the column of the heading, the mark of the
    // selection or not.
    let first_host = column(first_row, "qemu");
    let second_host = column(second_row, "  qemu") + 2;
    assert_eq!(
        first_host, second_host,
        "every host starts in one column:\n{first_row}\n{second_row}"
    );

    // The columns keep their order and their values stay whole where the
    // room allows: a column is cut at the right, never run into its
    // neighbour or the panel.
    for (name, value, row) in [
        ("MEM", "1.0G/4.0G", first_row),
        ("MEM", "256.0M/4.0G", second_row),
        ("DISK", "1.0K/2", first_row),
        ("NET", "4.1K/8", first_row),
    ] {
        let at = column(heading, name);
        assert!(
            skip(row, at).starts_with(value),
            "{value} starts under {name}:\n{heading}\n{row}"
        );
    }
    let disk = column(heading, "DISK");
    let net = column(heading, "NET");
    let memory = column(heading, "MEM");
    assert!(disk > memory, "the disk rates come after MEM: {heading}");
    assert!(net > disk, "the network comes after the disk: {heading}");
    assert!(
        net + 6 <= first_row.chars().count(),
        "the column of the network is inside the panel: {first_row}"
    );
}

#[test]
fn the_events_panel_sits_over_the_devices() {
    let panels = ui::panels(Rect::new(0, 0, 160, 40), 3, 8, 3, 8, columns());

    // The right column runs downwards: the events panel, and the devices
    // table under it.
    assert_eq!(panels.events.y, panels.vms.y);
    assert_eq!(panels.devices.y, panels.events.bottom());
    assert_eq!(panels.events.x, panels.devices.x);
    assert_eq!(panels.devices.width, panels.events.width);
    // The devices table has the rows it needs, and the charts the rest.
    assert!(
        panels.events.height >= 3,
        "the events panel is drawn: {:?}",
        panels.events
    );
    assert_eq!(panels.devices.height, 8);
    assert_eq!(panels.charts.y, panels.devices.bottom());
    assert_eq!(panels.charts.bottom(), 39);
}

#[test]
fn the_list_is_as_tall_as_its_vms_and_the_charts_take_the_rest() {
    // Three VMs: the border, the headings, the blank line under them, three
    // VMs of a row each with one more for the selected one, and the closing
    // border.
    let panels = ui::panels(Rect::new(0, 0, 160, 40), 0, 8, 3, 0, columns());
    assert_eq!(panels.vms.height, 4 + 3 + 1);
    // The list is drawn exactly that tall, and the charts start under it.
    assert_eq!(panels.charts.y, panels.vms.y + panels.vms.height);

    // The charts have every row between the list and the foot of the screen.
    assert_eq!(panels.charts.y, panels.vms.bottom());
    assert_eq!(
        panels.charts.bottom(),
        panels.vms.y + panels.vms.height + panels.charts.height
    );
    assert!(
        panels.charts.height > 6,
        "the charts fill the height: {:?}",
        panels.charts
    );

    // A single VM asks for a shorter list, and the charts get the rows.
    let one = ui::panels(Rect::new(0, 0, 160, 40), 0, 8, 1, 0, columns());
    assert_eq!(one.vms.height, 4 + 1 + 1);
    assert!(one.vms.height < panels.vms.height);
    assert!(one.charts.height > panels.charts.height);
}

#[test]
fn the_selected_vm_is_two_lines_deep_and_the_others_one() {
    let mut app = App::new(false);
    app.apply_sample(sample());
    let config = Config::default();
    // A tall screen, since a short one shows a single VM.
    ui::render_to_string(&mut app, &config, 120, 40);
    let text = ui::render_to_string(&mut app, &config, 120, 40);
    let lines: Vec<&str> = text.lines().collect();
    let row_of = |needle: &str| {
        lines
            .iter()
            .position(|line| line.contains(needle))
            .unwrap_or_else(|| panic!("{needle} is on the screen:\n{text}"))
    };

    // The selected VM, whose row the narrow screen does not cut: the sizes on
    // one line and the breakdown of them on the next.
    let sizes = row_of("1.0G/4.0G");
    let breakdown = row_of("f512M c256M a683M");
    assert_eq!(
        breakdown,
        sizes + 1,
        "the breakdown is on the line under the sizes:\n{text}"
    );
    assert_eq!(row_of("db-02"), breakdown + 1, "{text}");
    assert_eq!(row_of("build-"), breakdown + 2, "{text}");
    assert!(!text.contains("f128M"), "only one breakdown:\n{text}");

    // The breakdown starts under the sizes. The table indents the rows of a
    // two-line VM by the cells its name and state leave, so what is compared
    // is the text of the two rows, not their columns in the frame.
    let head: Vec<char> = lines[sizes].chars().collect();
    let under: Vec<char> = lines[breakdown].chars().collect();
    let at = |line: &[char], needle: &str| {
        let text: String = line.iter().collect();
        text.find(needle).map(|byte| text[..byte].chars().count())
    };
    assert_eq!(
        at(&head, "1.0G"),
        at(&under, "f512M"),
        "the breakdown starts where the sizes do:\n{}\n{}",
        lines[sizes],
        lines[breakdown]
    );
}

#[test]
fn the_devices_panel_is_a_table() {
    let mut app = App::new(false);
    let mut sample = sample();
    sample.domains[0].disks[0].name = "vda".to_string();
    sample.domains[0].interfaces[0].mac = Some("52:54:00:24:19:e4".to_string());
    app.apply_sample(sample);
    let config = Config::default();
    // Wide enough for the list and for the MAC of the interface beside the
    // name, the size and the readings.
    let text = ui::render_to_string(&mut app, &config, 160, 30);
    let lines: Vec<&str> = text.lines().collect();
    let panel = lines
        .iter()
        .position(|line| line.contains("disks and interfaces of web-01"))
        .expect("the devices panel is on the screen");

    // The cells of the panel, by character, since its borders take three
    // bytes each.
    let cell = |needle: &str| -> Vec<char> {
        // The panel's own rows: those under its title, cut at the column
        // where the panel ends.
        let title: Vec<char> = lines[panel].chars().collect();
        let left = title.iter().rposition(|c| *c == '╭').expect("the title");
        let right = title[left..]
            .iter()
            .position(|c| *c == '╮')
            .map(|at| at + left)
            .expect("the title ends");
        let line = lines[panel + 1..]
            .iter()
            .find(|line| {
                let chars: Vec<char> = line.chars().collect();
                chars.len() > right
                    && chars[right] == '│'
                    && chars[left..].iter().collect::<String>().contains(needle)
            })
            .unwrap_or_else(|| panic!("{needle} is not in the panel:\n{text}"));
        line.chars().skip(left + 1).take(right - left - 2).collect()
    };

    // The table has headings, and the names of the disks and of the
    // interfaces start in one column.
    let heading: String = cell("SIZE").iter().collect();
    assert!(
        heading.contains("SIZE"),
        "the table has headings: {heading}"
    );
    assert!(
        heading.contains("READINGS"),
        "the table has headings: {heading}"
    );
    let column = |needle: &str| {
        cell(needle)
            .windows(needle.len())
            .position(|window| window.iter().copied().eq(needle.chars()))
            .unwrap_or_else(|| panic!("{needle} is not in the panel:\n{text}"))
    };
    assert_eq!(
        column("vda"),
        column("vnet0"),
        "the disks and the interfaces start in one column"
    );

    // The panel has no host side line: the qemu memory and its psi are not
    // a disk or an interface. The URI in the VM list is not a part of it.
    assert!(
        !text.replace("qemu:///system", "").contains("qemu"),
        "the panel has no qemu line:\n{text}"
    );
    assert!(!text.contains("psi"), "the panel has no psi:\n{text}");
}

#[test]
fn the_memory_readings_line_up_with_the_readings_of_the_parts() {
    let mut app = App::new(false);
    app.apply_sample(sample());
    // The devices panel takes the column without the events, so it has the
    // rows for every reading of the memory.
    app.events_visible = false;
    let config = Config::default();
    // The size of the screen the devices panel is too narrow on for the
    // memory readings in pairs.
    let text = ui::render_to_string(&mut app, &config, 140, 44);
    // The rows of the devices panel, since the VM list and the charts have
    // readings of their own.
    let lines: Vec<Vec<char>> = text
        .lines()
        .skip_while(|line| !line.contains("disks and interfaces of"))
        .map(|line| line.chars().collect())
        .collect();
    let column = |needle: &str| -> (usize, String) {
        let needle: Vec<char> = needle.chars().collect();
        lines
            .iter()
            .find_map(|line| {
                line.windows(needle.len())
                    .position(|window| window == needle.as_slice())
                    .map(|at| (at, line.iter().collect()))
            })
            .unwrap_or_else(|| panic!("{needle:?} is not on the screen:\n{text}"))
    };

    let (latency, _) = column("latency ");
    for (label, value) in [
        ("used  ", "1.2G"),
        ("free  ", "512.0M"),
        ("avail ", "682.7M"),
        ("cache ", "256.0M"),
    ] {
        let (at, line) = column(label);
        assert_eq!(at, latency, "{label} starts where the readings do:\n{text}");
        assert!(
            line.contains(&format!("{label}{value}")),
            "{label} keeps its whole value: {line}\n{text}"
        );
    }
}

#[test]
fn the_interfaces_show_the_addresses_of_the_guest() {
    let mut app = App::new(false);
    let mut sample = sample();
    sample.domains[0].interfaces[0].name = Some("vnet0".to_string());
    app.apply_sample(sample);
    app.show_addresses(
        "qemu:///system",
        "web-01",
        "uuid-web-01".to_string(),
        vec![Address {
            interface: Some("eth0".to_string()),
            address: "192.168.1.10".to_string(),
            family: Some(4),
            prefix: Some(24),
            kind: "ipv4".to_string(),
        }],
    );
    let config = Config::default();
    // The address tells the host where the guest is, so it is whole even on
    // a screen whose devices panel has a narrow column for the readings. It
    // goes over the MAC, in the column of the size.
    for (width, height) in [(240, 40), (188, 44)] {
        let text = ui::render_to_string(&mut app, &config, width, height);
        let lines: Vec<&str> = text.lines().collect();
        let row = lines
            .iter()
            .position(|line| line.contains("vnet0"))
            .expect("the interface is on the screen");

        assert!(
            lines[row].contains("192.168.1.10/24"),
            "the interface has its whole address:\n{text}"
        );
        assert!(
            lines[row + 1].contains("52:54:00:11:22:33"),
            "the MAC is under the address:\n{text}"
        );
        let column = |line: &str, needle: &str| {
            line.chars().count() - line[line.find(needle).unwrap()..].chars().count()
        };
        assert_eq!(
            column(lines[row], "192.168.1.10"),
            column(lines[row + 1], "52:54:00:11:22:33"),
            "the address and the MAC start in one column:\n{text}"
        );
    }
}

#[test]
fn identical_vm_uuids_show_the_selected_connections_addresses() {
    let mut app = App::new(false);
    let mut first = sample();
    first.domains.truncate(1);
    let mut second = first.clone();
    let other_host = "qemu+ssh://second/system";
    second.host.uri = other_host.to_string();
    app.apply_sample(first);
    app.apply_sample(second);

    for (host, address) in [("qemu:///system", "192.0.2.10"), (other_host, "192.0.2.20")] {
        app.show_addresses(
            host,
            "web-01",
            "uuid-web-01".to_string(),
            vec![Address {
                interface: Some("eth0".to_string()),
                address: address.to_string(),
                family: Some(4),
                prefix: Some(24),
                kind: "ipv4".to_string(),
            }],
        );
    }

    let config = Config::default();
    let first = ui::render_to_string(&mut app, &config, 240, 40);
    assert!(first.contains("192.0.2.10/24"), "{first}");
    assert!(!first.contains("192.0.2.20/24"), "{first}");

    app.select_row(1);
    let second = ui::render_to_string(&mut app, &config, 240, 40);
    assert!(second.contains("192.0.2.20/24"), "{second}");
    assert!(!second.contains("192.0.2.10/24"), "{second}");
}

#[test]
fn a_short_panel_drops_the_blank_lines_before_a_part() {
    let mut app = App::new(false);
    let mut sample = sample();
    let mut second = sample.domains[0].disks[0].clone();
    second.name = "sda".to_string();
    sample.domains[0].disks.push(second);
    app.apply_sample(sample);
    app.show_addresses(
        "qemu:///system",
        "web-01",
        "uuid-web-01".to_string(),
        vec![Address {
            interface: Some("vnet0".to_string()),
            address: "192.168.151.10".to_string(),
            family: Some(4),
            prefix: Some(24),
            kind: "ipv4".to_string(),
        }],
    );
    let config = Config::default();
    // Two disks and an interface with its address over its MAC are more
    // rows than the panel has with a blank line between each.
    let text = ui::render_to_string(&mut app, &config, 188, 44);

    for needle in ["vda", "sda", "192.168.151.10/24", "52:54:00:11:22:33"] {
        assert!(
            text.contains(needle),
            "{needle} is in the devices panel:\n{text}"
        );
    }
}

#[test]
fn a_long_address_does_not_push_the_readings_out_of_the_panel() {
    let mut app = App::new(false);
    app.apply_sample(sample());
    app.show_addresses(
        "qemu:///system",
        "web-01",
        "uuid-web-01".to_string(),
        vec![Address {
            interface: Some("enp1s0".to_string()),
            address: "fd00:1234:5678:9abc:def0:1234:5678:9abc".to_string(),
            family: Some(6),
            prefix: Some(64),
            kind: "ipv6".to_string(),
        }],
    );
    let config = Config::default();

    for width in [100, 140, 160] {
        let text = ui::render_to_string(&mut app, &config, width, 40);

        let line = text
            .lines()
            .find(|line| line.contains("vnet0"))
            .expect("the interface is on the screen");

        // The readings are cut to the cells the panel gives them, so the
        // row ends with the panel's own border, one cell before the closing
        // `│`, and not written over the panel beside it.
        let chars: Vec<char> = line.chars().collect();
        let end = chars
            .iter()
            .rposition(|c| *c == '│')
            .expect("the row of the interface is inside the panel");
        assert_eq!(end + 1, chars.len(), "the row ends at the border: {line}");
        assert!(
            chars[end - 1] == ' ',
            "the row keeps a cell before its border: {line}"
        );
    }
}

#[test]
fn the_events_panel_is_hidden_while_there_are_no_events() {
    let mut app = App::new(false);
    app.apply_sample(sample());
    let config = Config::default();
    ui::render_to_string(&mut app, &config, 160, 40);
    let text = ui::render_to_string(&mut app, &config, 160, 40);
    assert!(!text.contains(" events "), "no events, no panel:\n{text}");
    assert!(!text.contains("no events yet"), "{text}");

    // The devices table takes the rows of the panel, from the top of the
    // column.
    let top = text.lines().nth(1).expect("the top border of the panels");
    assert!(
        top.contains("disks and interfaces"),
        "the devices table is at the top:\n{text}"
    );
}

#[test]
fn a_wide_screen_spreads_the_vm_columns_evenly() {
    let mut app = App::new(false);
    app.apply_sample(sample());
    let config = Config::default();
    ui::render_to_string(&mut app, &config, 240, 40);
    let text = ui::render_to_string(&mut app, &config, 240, 40);
    let heading = text
        .lines()
        .find(|line| line.contains(" HOST"))
        .expect("the headings are on the screen");
    let at = |name: &str| heading[..heading.find(name).unwrap()].chars().count();

    // The state is as wide as "running": the spare cells after it are as
    // many as the ones after the disk rates, which used to take them all.
    let after_state = at("VCPUS") - at("STATE") - "running".len();
    let after_disk = at("NET R/T") - at("DISK R/W") - "1.0K/2.0K".len();
    assert!(after_state >= 4, "the state has room after it:\n{heading}");
    assert!(
        after_disk <= after_state + 8,
        "the disk rates do not take the spare cells:\n{heading}"
    );
}

#[test]
fn a_long_address_wraps_in_the_size_column() {
    let mut app = App::new(false);
    let mut sample = sample();
    sample.domains[0].interfaces[0].name = Some("vnet0".to_string());
    app.apply_sample(sample);
    app.show_addresses(
        "qemu:///system",
        "web-01",
        "uuid-web-01".to_string(),
        vec![Address {
            interface: Some("enp1s0".to_string()),
            address: "fd00:1234:5678:9abc:def0:1234:5678:9abc".to_string(),
            family: Some(6),
            prefix: Some(64),
            kind: "ipv6".to_string(),
        }],
    );
    let config = Config::default();
    let text = ui::render_to_string(&mut app, &config, 188, 44);
    let lines: Vec<&str> = text.lines().collect();
    let row = lines
        .iter()
        .position(|line| line.contains("vnet0"))
        .expect("the interface is on the screen");

    // The address goes on over the next lines in its column, and the MAC
    // under it. The columns are counted in characters, since the charts and
    // the borders take more than a byte a cell.
    let start = lines[row][..lines[row].find("fd00").expect("the address is by the name")]
        .chars()
        .count();
    let mac = (row..lines.len())
        .find(|at| lines[*at].contains("52:54:00:11:22:33"))
        .expect("the MAC is under the address");
    let joined: String = lines[row..mac]
        .iter()
        .map(|line| {
            let rest: String = line.chars().skip(start).collect();
            rest.split_whitespace().next().unwrap_or("").to_string()
        })
        .collect();
    assert_eq!(
        joined, "fd00:1234:5678:9abc:def0:1234:5678:9abc/64",
        "the whole address:\n{text}"
    );
    // The readings keep their width.
    assert!(lines[row].contains("moved 4.0K/8.0K"), "{text}");
}

#[test]
fn clearing_the_screen_draws_every_cell_again() {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use ratatui::widgets::Paragraph;

    let mut terminal = Terminal::new(TestBackend::new(20, 2)).expect("a test terminal");
    let draw = |terminal: &mut Terminal<TestBackend>| {
        terminal
            .draw(|frame| frame.render_widget(Paragraph::new("libvirt-top"), frame.area()))
            .expect("draw a frame");
    };
    draw(&mut terminal);

    ui::clear_screen(&mut terminal).expect("clear the screen");
    assert!(
        !format!("{:?}", terminal.backend().buffer()).contains("libvirt-top"),
        "the screen is blank once cleared"
    );
    // The same frame again is written whole, not as the nothing it differs
    // by from the last one.
    draw(&mut terminal);
    assert!(
        format!("{:?}", terminal.backend().buffer()).contains("libvirt-top"),
        "the frame is drawn again"
    );
}

#[test]
fn one_event_takes_a_line_of_the_events_panel() {
    let mut app = App::new(false);
    app.apply_sample(sample());
    app.apply_event(events::error_event("qemu:///system", "web-01", "failed", 0));
    let config = Config::default();
    ui::render_to_string(&mut app, &config, 160, 40);
    let text = ui::render_to_string(&mut app, &config, 160, 40);

    // The title, the event and the closing border, and the devices table
    // under them.
    let lines: Vec<&str> = text.lines().collect();
    let title = lines
        .iter()
        .position(|line| line.contains("╭ events"))
        .expect("the events panel is drawn");
    assert!(lines[title + 1].contains("failed"), "{text}");
    assert!(lines[title + 2].contains("╰"), "the panel ends:\n{text}");
    assert!(
        lines[title + 3].contains("disks and interfaces"),
        "the devices table is right under it:\n{text}"
    );
}

#[test]
fn a_host_address_only_appears_beside_its_own_interface() {
    let mut app = App::new(false);
    let mut sample = sample();
    let interfaces = &mut sample.domains[0].interfaces;
    interfaces[0].name = Some("vnet0".to_string());
    interfaces.push(InterfaceStats {
        name: Some("vnet1".to_string()),
        mac: None,
        ..interfaces[0].clone()
    });
    app.apply_sample(sample);
    app.show_addresses(
        "qemu:///system",
        "web-01",
        "uuid-web-01".to_string(),
        vec![Address {
            interface: Some("vnet1".to_string()),
            address: "192.168.1.22".to_string(),
            family: Some(4),
            ..Default::default()
        }],
    );
    let text = ui::render_to_string(&mut app, &Config::default(), 240, 44);
    let rows: Vec<_> = text
        .lines()
        .filter(|line| line.contains("192.168.1.22"))
        .collect();
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert!(rows[0].contains("vnet1"));
}

/// The sample with a container after its VMs.
fn sample_with_a_container() -> Sample {
    let mut sample = sample();
    let mut container = domain("ct-04", DomainState::Running, 2, Some(5.0), 1_073_741_824);
    container.kind = DomainKind::Container;
    container.os = Some(OsFamily::Linux);
    container.balloon = Balloon {
        present: false,
        stats_period_set: false,
    };
    container.disks = Vec::new();
    sample.domains.push(container);
    sample
}

#[test]
fn a_container_is_marked_in_the_list() {
    let mut app = App::new(false);
    app.apply_sample(sample_with_a_container());
    app.select_row(3);

    ui::render_to_string(&mut app, &Config::default(), 160, 40);
    let text = ui::render_to_string(&mut app, &Config::default(), 160, 40);

    // The icon of a container goes before one of its operating system.
    assert!(text.contains("\u{f4b7} ct-04 "), "{text}");
    assert!(!text.contains("ct-04  ct"), "{text}");
    assert!(!text.contains("\u{f4b7} web-01"), "{text}");
    insta::assert_snapshot!(text);
}

#[test]
fn inspecting_a_container_does_not_blame_the_guest_agent() {
    let mut app = App::new(true);
    app.apply_sample(sample_with_a_container());
    app.select_row(3);
    app.show_inspect(
        "qemu:///system".to_string(),
        "ct-04".to_string(),
        "<domain type='lxc'/>".to_string(),
    );

    let text = ui::render_to_string(&mut app, &Config::default(), 160, 40);

    assert!(text.contains("<domain type='lxc'/>"), "{text}");
    assert!(!text.contains("guest agent"), "{text}");
}

#[test]
fn the_connect_popup_is_stable() {
    let mut app = App::new(true);
    app.apply_sample(sample());
    let display = |protocol, port| {
        Target::Display(Display {
            protocol,
            address: "127.0.0.1".to_string(),
            port,
        })
    };
    app.show_targets(
        "qemu:///system".to_string(),
        "web-01".to_string(),
        vec![
            display(Protocol::Vnc, 5900),
            display(Protocol::Spice, 5901),
            Target::Console,
        ],
    );

    let text = ui::render_to_string(&mut app, &Config::default(), 160, 40);

    insta::assert_snapshot!(text);
}

#[test]
fn a_failed_connection_shows_its_whole_reason() {
    let mut app = App::new(true);
    app.apply_sample(sample());
    app.connect_failed(
        "qemu+ssh://server/system",
        "web-01".to_string(),
        "no SSH tunnel to server: root@server: Permission denied (publickey,password)".to_string(),
    );

    let text = ui::render_to_string(&mut app, &Config::default(), 160, 40);

    assert!(text.contains("Cannot connect to web-01"), "{text}");
    assert!(
        text.contains("no SSH tunnel to server: root@server: Permission"),
        "{text}"
    );
    assert!(text.contains("(publickey,password)"), "{text}");
    assert!(text.contains("esc    close"), "{text}");
}

#[test]
fn a_short_screen_shows_more_than_one_vm() {
    let mut app = App::new(false);
    app.apply_sample(sample());
    let text = ui::render_to_string(&mut app, &Config::default(), 120, 24);

    for name in ["web-01", "db-02", "build-"] {
        assert!(text.contains(name), "{name} is on the screen:\n{text}");
    }
}

#[test]
fn the_commands_popup_is_stable() {
    let mut app = App::new(true);
    app.apply_sample(sample());
    app.open_commands();

    let text = ui::render_to_string(&mut app, &Config::default(), 160, 40);

    insta::assert_snapshot!(text);
}

#[test]
fn the_commands_say_once_that_they_need_the_rw_flag() {
    let mut app = App::new(false);
    app.apply_sample(sample());
    let config = Config::default();
    let text = ui::render_to_string(&mut app, &config, 160, 40);
    assert!(text.starts_with("libvirt-top  read-only  system"), "{text}");
    assert!(!text.contains("shutdown"), "there is no panel:\n{text}");

    app.open_commands();
    let text = ui::render_to_string(&mut app, &config, 160, 40);
    assert_eq!(text.matches("needs --rw").count(), 1, "{text}");
    let dim = config.colors.color("dim");
    let colour = |app: &mut App, needle| ui::colour_of(app, &config, needle, 40);
    assert_eq!(colour(&mut app, "shutdown"), Some(dim));
    assert_ne!(colour(&mut app, "  inspect  "), Some(dim));
}

#[test]
fn the_header_shows_the_main_keys_that_fit() {
    let mut app = App::new(true);
    app.apply_sample(sample());
    let mut config = Config::default();
    config.keymap.connect = "o".to_string();

    let wide = ui::render_to_string(&mut app, &config, 160, 40);
    let header = wide.lines().next().expect("the header");
    assert!(
        header
            .trim_end()
            .ends_with("enter commands  o connect  i inspect  / filter  1-7 sort  h help"),
        "{header}"
    );

    // A narrow screen keeps what it says about the host, and the help key.
    let narrow = ui::render_to_string(&mut app, &config, 60, 24);
    let header = narrow.lines().next().expect("the header");
    assert!(
        header.starts_with("libvirt-top  system  16 CPUs  30.0 GiB"),
        "{header}"
    );
    assert!(header.contains("h help"), "{header}");
    assert!(!header.contains("1-7 sort"), "{header}");
}

#[test]
fn the_inspect_popup_is_as_large_as_its_text() {
    let mut app = App::new(false);
    app.apply_sample(sample());
    let borders = |text: &str| -> (usize, usize) {
        let top = text
            .lines()
            .position(|line| line.contains(" inspect ") && line.contains("── inspect"))
            .unwrap_or_else(|| panic!("the popup is on the screen:\n{text}"));
        let line = text.lines().nth(top).expect("the top border");
        let from = line[..line.find(" inspect ").expect("the title")]
            .rfind('╭')
            .expect("the corner");
        let width = line[from..].chars().position(|one| one == '╮');
        let left = line[..from].chars().count();
        let height = text
            .lines()
            .skip(top)
            .position(|line| line.chars().nth(left) == Some('╰'));
        (
            width.expect("the corner") + 1,
            height.expect("the foot") + 1,
        )
    };
    let xml = "<domain type='kvm'>\n  <name>web-01</name>\n</domain>";
    app.show_inspect("qemu:///system".into(), "web-01".into(), xml.into());
    let config = Config::default();
    let small = borders(&ui::render_to_string(&mut app, &config, 160, 40));
    assert_eq!(small.1, 6, "the name, three lines of XML and the border");
    assert!(small.0 < 60, "{small:?}");

    // Scrolling moves the text, not the popup.
    app.inspect_scroll = 2;
    let scrolled = borders(&ui::render_to_string(&mut app, &config, 160, 40));
    assert_eq!(scrolled, small);

    // A long text still stops at the edges of the screen.
    let long = format!("{}\n", "x".repeat(300)).repeat(100);
    app.show_inspect("qemu:///system".into(), "web-01".into(), long);
    let large = borders(&ui::render_to_string(&mut app, &config, 160, 40));
    assert_eq!(large, (156, 38));
}

/// Draw the screen and click the cell where `needle` starts.
fn click(app: &mut App, needle: &str) {
    let area = Rect::new(0, 0, 160, 40);
    let text = ui::render_to_string(app, &Config::default(), area.width, area.height);
    let (row, column) = text
        .lines()
        .enumerate()
        .find_map(|(row, line)| {
            let byte = line.find(needle)?;
            Some((row as u16, line[..byte].chars().count() as u16))
        })
        .unwrap_or_else(|| panic!("{needle} is on the screen:\n{text}"));
    click_at(app, row, column);
}

/// Click a cell of the screen `click` draws.
fn click_at(app: &mut App, row: u16, column: u16) {
    let panels = ui::panels(
        Rect::new(0, 0, 160, 40),
        app.events_lines(),
        app.events_height,
        app.visible_domains().len(),
        app.devices_rows,
        app.list_widths,
    );
    ui::select_at(app, &panels, row, column);
}

/// The TUI with the popup that offers VNC, SPICE and the console.
fn app_with_targets() -> App {
    let mut app = App::new(true);
    app.apply_sample(sample());
    let display = |protocol, port| {
        Target::Display(Display {
            protocol,
            address: "127.0.0.1".to_string(),
            port,
        })
    };
    app.show_targets(
        "qemu:///system".to_string(),
        "web-01".to_string(),
        vec![
            display(Protocol::Vnc, 5900),
            display(Protocol::Spice, 5901),
            Target::Console,
        ],
    );
    app
}

#[test]
fn a_click_on_a_vm_opens_its_commands_and_a_click_on_one_runs_it() {
    let mut app = App::new(true);
    app.apply_sample(sample());

    click(&mut app, "db-02");
    assert_eq!(app.selected, 1);
    assert!(
        matches!(&app.popup, Some(Popup::Commands { uuid, .. }) if uuid == "uuid-db-02"),
        "{:?}",
        app.popup
    );
    click(&mut app, "reboot");
    assert!(
        matches!(&app.popup, Some(Popup::Confirm { action: Action::Reboot, domain, .. }) if domain == "db-02"),
        "{:?}",
        app.popup
    );
    assert_eq!(app.take_pending_action(), None, "it asks first");
    click(&mut app, "run it");
    assert_eq!(app.popup, None);
    assert!(matches!(
        app.take_pending_action(),
        Some((Action::Reboot, _, domain)) if domain == "db-02"
    ));

    app.pending_requests.clear();
    app.open_commands();
    click(&mut app, "connect    ");
    assert!(matches!(
        app.take_pending_request(),
        Some(libvirt_top::model::Request::Targets { domain, .. }) if domain == "db-02"
    ));

    app.open_commands();
    click(&mut app, "inspect    ");
    assert!(matches!(
        app.take_pending_request(),
        Some(libvirt_top::model::Request::Xml { domain, .. }) if domain == "db-02"
    ));
}

#[test]
fn a_click_on_a_container_opens_its_commands() {
    let mut app = App::new(true);
    app.apply_sample(sample_with_a_container());

    click(&mut app, "ct-04");

    assert!(matches!(&app.popup, Some(Popup::Commands { uuid, .. }) if uuid == "uuid-ct-04"));
}

#[test]
fn a_click_on_cancel_does_not_run_the_command() {
    let mut app = App::new(true);
    app.apply_sample(sample());

    app.open_commands();
    click(&mut app, "shutdown");
    click(&mut app, "esc    cancel");
    assert_eq!(app.popup, None);
    assert_eq!(app.take_pending_action(), None);

    app.open_commands();
    click(&mut app, "esc    close");
    assert_eq!(app.popup, None);
}

#[test]
fn a_click_on_the_border_of_the_list_opens_nothing() {
    let mut app = App::new(true);
    app.apply_sample(sample());
    ui::render_to_string(&mut app, &Config::default(), 160, 40);
    let vms = ui::panels(
        Rect::new(0, 0, 160, 40),
        0,
        7,
        3,
        app.devices_rows,
        app.list_widths,
    )
    .vms;

    for row in [vms.y, vms.y + 1, vms.bottom() - 1] {
        click_at(&mut app, row, vms.x + 2);
        assert_eq!(app.popup, None);
    }
}

#[test]
fn a_click_picks_a_display() {
    let mut app = app_with_targets();
    click(&mut app, "SPICE");
    assert_eq!(app.popup, None);
    let connection = app.take_pending_connection().expect("a connection");
    assert!(connection.target.label().starts_with("SPICE"));

    let mut app = app_with_targets();
    click(&mut app, "enter  connect");
    let connection = app.take_pending_connection().expect("a connection");
    assert!(connection.target.label().starts_with("VNC"));

    let mut app = app_with_targets();
    click(&mut app, "esc    cancel");
    assert_eq!(app.popup, None);
    assert_eq!(app.take_pending_connection(), None);
}

#[test]
fn a_click_does_not_go_through_a_popup() {
    let mut app = app_with_targets();
    // The text of the popup that is not a choice does nothing.
    click(&mut app, "Connect to web-01");
    assert!(app.popup.is_some());

    // Beside the popup, the click closes it and touches nothing under it.
    click(&mut app, "db-02");
    assert_eq!(app.popup, None);
    assert_eq!(app.selected, 0);
    assert_eq!(app.take_pending_connection(), None);
}

#[test]
fn a_click_closes_a_popup_with_nothing_to_pick() {
    let mut app = App::new(true);
    app.apply_sample(sample());
    app.connect_failed("qemu:///system", "web-01".to_string(), "no".to_string());

    click(&mut app, "esc    close");

    assert_eq!(app.popup, None);
}

#[test]
fn the_devices_panel_takes_only_the_rows_of_its_parts() {
    let mut app = App::new(false);
    app.apply_sample(sample());
    let text = ui::render_to_string(&mut app, &Config::default(), 160, 40);
    let lines: Vec<&str> = text.lines().collect();

    // A border, the headings, the memory in two rows, a disk, an interface.
    let vnet = lines
        .iter()
        .position(|line| line.contains("vnet0"))
        .expect("the interface is on the screen");
    assert_eq!(vnet, 7, "{text}");
    // The memory readings line up in pairs.
    let at = |line: &str, needle: &str| {
        let byte = line
            .find(needle)
            .unwrap_or_else(|| panic!("{needle}:\n{text}"));
        line[..byte].chars().count()
    };
    assert_eq!(at(lines[4], "used  "), at(lines[5], "avail "));
    assert_eq!(at(lines[4], "free  "), at(lines[5], "cache "));
    // The charts run to the right edge of the screen.
    let charts = lines
        .iter()
        .find(|line| line.contains("cpu % of"))
        .expect("the charts are on the screen");
    assert_eq!(charts.chars().filter(|one| *one == '╮').count(), 2);
    assert_eq!(charts.chars().count(), 160);
}

/// Hold the left button on a cell, move the mouse and let it go.
fn drag(app: &mut App, from: (u16, u16), to: (u16, u16)) -> ui::Panels {
    use ratatui::crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
    let area = Rect::new(0, 0, 160, 40);
    ui::render_to_string(app, &Config::default(), 160, 40);
    let panels = ui::panels_of(app, area);
    ui::select_at(app, &panels, from.0, from.1);
    for (kind, (row, column)) in [
        (MouseEventKind::Drag(MouseButton::Left), to),
        (MouseEventKind::Up(MouseButton::Left), to),
    ] {
        app.on_mouse(MouseEvent {
            kind,
            column,
            row,
            modifiers: KeyModifiers::NONE,
        });
    }
    ui::render_to_string(app, &Config::default(), 160, 40);
    ui::panels_of(app, area)
}

#[test]
fn every_border_between_panels_can_be_dragged() {
    let mut app = App::new(false);
    app.apply_sample(sample());
    app.apply_event(events::error_event("qemu:///system", "web-01", "failed", 0));
    let area = Rect::new(0, 0, 160, 40);
    ui::render_to_string(&mut app, &Config::default(), 160, 40);
    let before = ui::panels_of(&app, area);

    // The list and the panels beside it.
    let border = before.vms.right() - 1;
    let after = drag(&mut app, (4, border), (4, border + 10));
    assert_eq!(after.vms.width, before.vms.width + 10);
    assert_eq!(after.devices.width, before.devices.width - 10);

    // The charts, taken by the title of one of them.
    let charts = after.charts.y;
    let after = drag(&mut app, (charts, 30), (charts + 6, 30));
    assert_eq!(after.charts.y, charts + 6);
    assert_eq!(after.vms.bottom(), after.charts.y);
    assert_eq!(after.devices.bottom(), after.charts.y);

    // The events panel and the devices table.
    let foot = after.events.bottom() - 1;
    let column = after.events.x + 5;
    let after = drag(&mut app, (foot, column), (foot + 2, column));
    assert_eq!(after.events.height, before.events.height + 2);
    assert_eq!(after.devices.y, after.events.bottom());

    // The charts among each other.
    let text = ui::render_to_string(&mut app, &Config::default(), 160, 40);
    let find = |text: &str, needle: &str| -> (u16, u16) {
        text.lines()
            .enumerate()
            .find_map(|(row, line)| {
                let byte = line.find(needle)?;
                Some((row as u16, line[..byte].chars().count() as u16))
            })
            .unwrap_or_else(|| panic!("{needle}:\n{text}"))
    };
    let (row, column) = find(&text, "╭ memory of");
    drag(&mut app, (row + 2, column), (row + 2, column - 20));
    let (disk, _) = find(&text, "╭ disk i/o");
    drag(&mut app, (disk, 5), (disk + 3, 5));
    let text = ui::render_to_string(&mut app, &Config::default(), 160, 40);
    assert_eq!(find(&text, "╭ memory of"), (row, column - 20), "{text}");
    assert_eq!(find(&text, "╭ disk i/o").0, disk + 3, "{text}");

    assert_eq!(app.popup, None, "a drag opens no commands");
}

#[test]
fn a_drag_off_the_screen_leaves_every_panel_a_line() {
    let mut app = App::new(false);
    app.apply_sample(sample());
    app.apply_event(events::error_event("qemu:///system", "web-01", "failed", 0));
    ui::render_to_string(&mut app, &Config::default(), 160, 40);
    let panels = ui::panels_of(&app, Rect::new(0, 0, 160, 40));
    let (list, charts) = (panels.vms.right() - 1, panels.charts.y);
    let foot = (panels.events.bottom() - 1, panels.events.x + 5);

    for (from, to) in [
        ((4, list), (4, 0)),
        ((4, 20), (4, 500)),
        ((charts, 30), (0, 30)),
        (foot, (500, foot.1)),
    ] {
        let after = drag(&mut app, from, to);
        for panel in [after.vms, after.events, after.devices, after.charts] {
            assert!(panel.width >= 20 && panel.height >= 3, "{after:?}");
            assert!(panel.right() <= 160 && panel.bottom() <= 39, "{after:?}");
        }
    }

    // A smaller terminal still draws with the sizes of the larger one.
    app.sizes.top = Some(100);
    app.sizes.list = Some(500);
    app.sizes.chart_column = Some(500);
    app.sizes.chart_row = Some(500);
    for (width, height) in [(80, 24), (40, 12), (20, 8), (5, 3)] {
        ui::render_to_string(&mut app, &Config::default(), width, height);
    }
}

#[test]
fn the_host_column_shows_the_uri_of_the_connection() {
    for uri in ["qemu:///system", "qemu:///session", "lxc:///system"] {
        let mut app = App::new(false);
        let mut sample = sample();
        sample.host.uri = uri.to_string();
        app.apply_sample(sample);

        ui::render_to_string(&mut app, &Config::default(), 160, 40);
        let text = ui::render_to_string(&mut app, &Config::default(), 160, 40);

        let row = text
            .lines()
            .find(|line| line.contains("db-02"))
            .unwrap_or_else(|| panic!("the VM is on the screen:\n{text}"));
        assert!(row.contains(&format!("{uri} ")), "{row}");
    }
}

/// The text of the events panel on a screen of `width`, a line each.
fn events_panel(app: &mut App, width: u16) -> Vec<String> {
    ui::render_to_string(app, &Config::default(), width, 50);
    let text = ui::render_to_string(app, &Config::default(), width, 50);
    let panel = ui::panels_of(app, Rect::new(0, 0, width, 50)).events;
    text.lines()
        .skip(panel.y as usize + 1)
        .take(panel.height as usize - 2)
        .map(|line| {
            line.chars()
                .skip(panel.x as usize + 1)
                .take(panel.width as usize - 2)
                .collect()
        })
        .collect()
}

#[test]
fn a_long_event_wraps_and_none_of_it_is_lost() {
    let reason = "libvirt: error: Requested operation is not valid: domain is not running";
    for width in [120, 140, 160, 240] {
        let mut app = App::new(false);
        app.apply_sample(sample());
        app.apply_event(events::error_event(
            "qemu:///system",
            "cachyos-desktop",
            reason,
            events::now_ms() - 60_000,
        ));

        let lines = events_panel(&mut app, width);
        assert!(
            lines[0].trim_end().ends_with("1m"),
            "the age is on the first line at {width}: {lines:?}"
        );
        let words: Vec<&str> = lines
            .iter()
            .flat_map(|line| line.split_whitespace())
            .collect();
        for word in ["system", "cachyos-desktop", "error"]
            .into_iter()
            .chain(reason.split_whitespace())
        {
            assert!(words.contains(&word), "{word} at {width}: {lines:?}");
        }
    }
}

#[test]
fn the_icon_of_the_operating_system_is_before_the_name() {
    let mut app = App::new(false);
    let mut sample = sample();
    sample.domains[0].os = Some(OsFamily::Linux);
    sample.domains[1].os = Some(OsFamily::Macos);
    app.apply_sample(sample);
    let mut config = Config::default();

    ui::render_to_string(&mut app, &config, 160, 40);
    let text = ui::render_to_string(&mut app, &config, 160, 40);
    // The check mark of the guest agent stays after the name.
    assert!(text.contains("\u{f17c} web-01  ✓"), "{text}");
    assert!(text.contains("\u{f179} db-02"), "{text}");
    // A VM nothing is known about has no icon, and its name lines up.
    assert!(text.contains("   build-03"), "{text}");

    config.os_icons = false;
    let text = ui::render_to_string(&mut app, &config, 160, 40);
    assert!(!text.contains('\u{f17c}'), "{text}");
    assert!(text.contains("web-01  ✓"), "{text}");
}

#[test]
fn a_long_reason_goes_under_its_event_on_a_narrow_panel() {
    let mut app = App::new(false);
    let mut sample = sample();
    for (domain, name, os) in [
        (0, "cachyos", OsFamily::Linux),
        (1, "macos", OsFamily::Macos),
        (2, "win11", OsFamily::Windows),
    ] {
        sample.domains[domain].name = name.to_string();
        sample.domains[domain].os = Some(os);
    }
    app.apply_sample(sample);
    let now = events::now_ms();
    for (kind, detail) in [
        (
            "start",
            "libvirt: error: Requested operation is not valid: domain is already running",
        ),
        ("error", "the guest agent is not connected"),
    ] {
        app.apply_event(Event {
            host: "qemu:///system".to_string(),
            domain: "cachyos".to_string(),
            kind: kind.to_string(),
            detail: Some(detail.to_string()),
            at_ms: now - 60_000,
        });
    }

    ui::render_to_string(&mut app, &Config::default(), 139, 40);
    let text = ui::render_to_string(&mut app, &Config::default(), 139, 40);

    insta::assert_snapshot!(text);
}

#[test]
fn a_container_keeps_its_tag_without_the_icons() {
    let mut app = App::new(false);
    app.apply_sample(sample_with_a_container());
    let config = Config {
        os_icons: false,
        ..Config::default()
    };

    ui::render_to_string(&mut app, &config, 160, 40);
    let text = ui::render_to_string(&mut app, &config, 160, 40);

    assert!(text.contains("ct-04  ct"), "{text}");
}

#[test]
fn the_memory_breakdown_does_not_widen_its_column() {
    let mut app = App::new(false);
    app.apply_sample(sample());

    ui::render_to_string(&mut app, &Config::default(), 139, 40);
    let text = ui::render_to_string(&mut app, &Config::default(), 139, 40);

    let heading = text
        .lines()
        .find(|line| line.contains("HOST"))
        .expect("the headings");
    let gap = heading.find("DISK").expect("DISK") - heading.find("MEM").expect("MEM");
    assert!(gap <= 14, "MEM is {gap} cells wide:\n{text}");
    // The breakdown is whole: it runs on under the rates.
    assert!(text.contains("f512M c256M a683M"), "{text}");
}

/// Which column the header says the list is sorted by, and which way.
fn sorted_by(app: &mut App) -> String {
    let text = ui::render_to_string(app, &Config::default(), 160, 40);
    let header = text.lines().next().expect("the header").to_string();
    let sort = header.split("  sort ").nth(1).unwrap_or_default();
    sort.split("  ")
        .next()
        .unwrap_or_default()
        .trim()
        .to_string()
}

#[test]
fn a_click_on_a_heading_sorts_by_its_column() {
    let mut app = App::new(false);
    app.apply_sample(sample());
    ui::render_to_string(&mut app, &Config::default(), 160, 40);

    for (heading, sort) in [
        ("HOST", "HOST"),
        ("NAME ", "NAME"),
        ("STATE", "STATE"),
        ("VCPUS", "VCPUS"),
        ("CPU%", "CPU%"),
        ("MEM ", "MEM"),
        ("DISK R/W", "DISK R/W"),
        ("NET R/T", "NET RX/TX"),
    ] {
        // The header names the column too once the list is sorted by it.
        app.sort = None;
        click(&mut app, heading);
        assert_eq!(sorted_by(&mut app), format!("{sort} ^"));
        let panels = ui::panels_of(&app, Rect::new(0, 0, 160, 40));
        assert_eq!(app.panel, Panel::Vms);
        assert_eq!(app.popup, None, "a heading opens no commands");

        // Another click on the same heading turns the list around.
        let text = ui::render_to_string(&mut app, &Config::default(), 160, 40);
        let row = panels.vms.y + 1;
        let line = text.lines().nth(row as usize).expect("the headings");
        let byte = line.find(heading).expect("the heading");
        click_at(&mut app, row, line[..byte].chars().count() as u16);
        assert_eq!(sorted_by(&mut app), format!("{sort} v"));
    }
}

#[test]
fn a_click_sorts_from_the_first_to_the_last_cell_of_a_column() {
    let mut app = App::new(false);
    app.apply_sample(sample());
    // The first frame measures the columns.
    ui::render_to_string(&mut app, &Config::default(), 160, 40);
    let text = ui::render_to_string(&mut app, &Config::default(), 160, 40);
    let line = text.lines().nth(2).expect("the headings");
    let at = |needle: &str| {
        let byte = line.find(needle).expect("the heading");
        line[..byte].chars().count() as u16
    };

    for (column, sort) in [
        (at("MEM"), "MEM ^"),
        (at("DISK") - 1, "MEM v"),
        (at("DISK"), "DISK R/W ^"),
    ] {
        click_at(&mut app, 2, column);
        assert_eq!(sorted_by(&mut app), sort);
    }

    // The blank line under the headings is not one of them.
    app.sort = None;
    click_at(&mut app, 3, at("MEM"));
    assert_eq!(app.sort, None);
}
