// ABOUTME: Tests of what inspecting a VM does to the numbers it collected.
// ABOUTME: The XML resets the popup, and it must not reset the numbers read.

use libvirt_top::app::App;
use libvirt_top::guest::GuestInfo;
use libvirt_top::meminfo::MemInfo;
use libvirt_top::model::Request;
use libvirt_top::sample::{
    Balloon, Cgroup, Cpu, Disk, Domain, DomainKind, DomainState, HostInfo, Memory, Net, Sample,
};

const HOST: &str = "test:///default";
const DOMAIN: &str = "web";
const UUID: &str = "uuid-web";

/// A sample with one running domain.
fn sample() -> Sample {
    Sample {
        at_ms: 0,
        interval_ms: 1000,
        host: HostInfo {
            uri: HOST.to_string(),
            ..HostInfo::default()
        },
        domains: vec![Domain {
            id: Some(1),
            uuid: UUID.to_string(),
            name: DOMAIN.to_string(),
            state: DomainState::Running,
            persistent: true,
            vcpus: 1,
            memory: Memory::default(),
            balloon: Balloon {
                present: false,
                stats_period_set: false,
            },
            kind: DomainKind::Vm,
            os: None,
            agent_connected: None,
            cpu: Cpu {
                time_ns: None,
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
        }],
        errors: Vec::new(),
    }
}

fn meminfo() -> MemInfo {
    MemInfo {
        total_bytes: Some(1024 * 1024 * 1024),
        swap_total_bytes: Some(4 * 1024 * 1024 * 1024),
        swap_free_bytes: Some(2 * 1024 * 1024 * 1024),
        ..MemInfo::default()
    }
}

#[test]
fn the_meminfo_of_an_inspect_survives_the_xml_that_follows_it() {
    let mut app = App::new(true);
    app.apply_sample(sample());

    // The requests go out together and the agent may answer before libvirt
    // has the XML, so the meminfo can arrive first.
    app.show_meminfo(HOST, UUID.to_string(), DOMAIN.to_string(), meminfo());
    app.show_inspect(
        HOST.to_string(),
        DOMAIN.to_string(),
        "<domain/>".to_string(),
    );

    assert_eq!(
        app.meminfo(HOST, UUID),
        Some(&meminfo()),
        "the numbers hold whatever order the answers came in"
    );
}

#[test]
fn the_vms_on_the_screen_are_asked_without_being_inspected() {
    let mut app = App::new(true);
    app.guest_meminfo_enabled = true;
    app.apply_sample(sample());
    // The addresses of the selection are asked for too.
    assert!(matches!(
        app.take_pending_request(),
        Some(Request::Interfaces { .. })
    ));

    app.request_meminfo_for_screen(5);

    assert_eq!(
        app.take_pending_request(),
        Some(Request::MemInfo {
            host: HOST.to_string(),
            domain: DOMAIN.to_string(),
            uuid: UUID.to_string(),
            xml_name: DOMAIN.to_string(),
        })
    );
    assert_eq!(app.take_pending_request(), None);
    assert_eq!(app.popup, None, "the poll must not open the popup");
}

#[test]
fn the_popup_of_an_inspect_that_has_no_meminfo_yet_shows_the_placeholder() {
    let mut app = App::new(true);
    app.apply_sample(sample());

    app.show_inspect(
        HOST.to_string(),
        DOMAIN.to_string(),
        "<domain/>".to_string(),
    );

    assert_eq!(app.meminfo, None);
    assert_eq!(app.meminfo(HOST, UUID), None);
}

#[test]
fn replies_for_a_shared_uuid_stay_with_their_own_connection() {
    let mut app = App::new(true);
    let first = sample();
    let mut second = first.clone();
    let other_host = "test://second/default";
    second.host.uri = other_host.to_string();
    app.apply_sample(first);
    app.apply_sample(second);
    app.show_inspect(
        HOST.to_string(),
        DOMAIN.to_string(),
        "<domain/>".to_string(),
    );
    app.show_meminfo(HOST, UUID.to_string(), DOMAIN.to_string(), meminfo());

    let other_memory = MemInfo {
        total_bytes: Some(4096),
        ..meminfo()
    };
    app.show_meminfo(
        other_host,
        UUID.to_string(),
        DOMAIN.to_string(),
        other_memory.clone(),
    );
    app.show_guest(other_host, DOMAIN.to_string(), GuestInfo::default());

    assert_eq!(app.meminfo, Some(meminfo()));
    assert_eq!(app.guest, None);
    assert_eq!(app.meminfo(HOST, UUID), Some(&meminfo()));
    assert_eq!(app.meminfo(other_host, UUID), Some(&other_memory));
}
