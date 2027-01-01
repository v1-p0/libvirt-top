// ABOUTME: Integration tests for the libvirt source using libvirt's test driver.
// ABOUTME: The test driver is a real driver, so no daemon or VM is needed.

use std::path::Path;
use std::thread::sleep;
use std::time::Duration;

use libvirt_top::actions::Action;
use libvirt_top::libvirt::LibvirtSource;
use libvirt_top::sample::DomainState;

/// Absolute `test://` URI for a fixture file.
fn fixture_uri(name: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../tests/fixtures/{name}"));
    let path = path.canonicalize().expect("the fixture exists");
    format!("test://{}", path.display())
}

#[test]
fn default_driver_reports_the_test_domain() {
    let mut source = LibvirtSource::open("test:///default", false).expect("open test driver");
    let sample = source.sample().expect("sample");

    assert_eq!(sample.host.uri, "test:///default");
    assert_eq!(sample.host.cpus, 16);
    assert_eq!(sample.host.memory_bytes, 3_u64 * 1024 * 1024 * 1024);

    assert_eq!(sample.domains.len(), 1);
    let domain = &sample.domains[0];
    assert_eq!(domain.name, "test");
    assert_eq!(domain.id, Some(1));
    assert_eq!(domain.state, DomainState::Running);
    assert!(domain.persistent);
    assert_eq!(domain.vcpus, 2);
    assert_eq!(domain.memory.max_bytes, 8_u64 * 1024 * 1024 * 1024);
    assert_eq!(
        domain.memory.used_bytes, None,
        "the test driver has no balloon device"
    );
    assert!(!domain.balloon.present);
    assert!(domain.cpu.time_ns.is_some());
    assert_eq!(
        domain.cpu.percent, None,
        "the first tick cannot have a rate"
    );
}

#[test]
fn a_second_tick_reports_a_cpu_rate() {
    let mut source = LibvirtSource::open("test:///default", false).expect("open test driver");
    source.sample().expect("prime the counters");
    sleep(Duration::from_millis(50));
    let sample = source.sample().expect("sample");

    let percent = sample.domains[0].cpu.percent.expect("rate after two ticks");
    assert!(
        (0.0..=100.0).contains(&percent),
        "percent out of range: {percent}"
    );
    assert!(
        sample.interval_ms >= 50,
        "interval was {}",
        sample.interval_ms
    );
}

#[test]
fn fixture_reports_every_state_and_size() {
    let mut source =
        LibvirtSource::open(&fixture_uri("three-domains.xml"), false).expect("open fixture");
    let sample = source.sample().expect("sample");

    let names: Vec<&str> = sample
        .domains
        .iter()
        .map(|domain| domain.name.as_str())
        .collect();
    assert_eq!(names, ["alpha", "beta", "gamma"]);

    let alpha = &sample.domains[0];
    assert_eq!(alpha.state, DomainState::Running);
    assert_eq!(alpha.vcpus, 2);
    assert_eq!(alpha.memory.max_bytes, 1024 * 1024 * 1024);
    assert_eq!(alpha.memory.used_bytes, None);

    let beta = &sample.domains[1];
    assert_eq!(beta.state, DomainState::Paused);
    assert_eq!(beta.vcpus, 4);

    let gamma = &sample.domains[2];
    assert_eq!(gamma.state, DomainState::Shutoff);
    assert_eq!(gamma.id, None);
    assert_eq!(gamma.vcpus, 1);
    assert_eq!(
        gamma.memory.used_bytes,
        Some(0),
        "a domain that is shut off uses no memory"
    );
    assert_eq!(gamma.memory.max_bytes, 512 * 1024 * 1024);

    sleep(Duration::from_millis(20));
    let second = source.sample().expect("second sample");
    let alpha = second
        .domains
        .iter()
        .find(|domain| domain.name == "alpha")
        .expect("alpha");
    assert!(alpha.cpu.percent.is_some(), "running domain needs a rate");
    for name in ["beta", "gamma"] {
        let domain = second
            .domains
            .iter()
            .find(|domain| domain.name == name)
            .expect("domain");
        assert_eq!(domain.cpu.percent, None, "{name} is not running");
    }
}

#[test]
fn read_write_connections_are_allowed() {
    let source = LibvirtSource::open("test:///default", true);
    assert!(source.is_ok(), "read-write open failed: {:?}", source.err());
}

#[test]
fn the_lifecycle_actions_change_the_domain() {
    let uri = fixture_uri("lifecycle.xml");
    let mut source = LibvirtSource::open(&uri, true).expect("open the fixture");

    let sample = source.sample().expect("sample");
    assert_eq!(sample.domains[0].state, DomainState::Shutoff);

    source
        .run_action("alpha", &Action::Start)
        .expect("start the domain");
    let sample = source.sample().expect("sample");
    assert_eq!(sample.domains[0].state, DomainState::Running);

    source
        .run_action("alpha", &Action::Shutdown)
        .expect("shut the domain down");
    let sample = source.sample().expect("sample");
    assert_eq!(sample.domains[0].state, DomainState::Shutoff);
}

#[test]
fn a_domain_without_a_guest_agent_has_no_meminfo() {
    let source = LibvirtSource::open("test:///default", true).expect("open test driver");

    let error = source
        .meminfo("test")
        .expect_err("the test driver has no guest agent");

    assert!(!error.to_string().is_empty());
}

#[test]
fn a_connection_error_hides_the_credentials() {
    let (user, password) = ("user", "secret");
    let uri = format!("qemu+ssh://{user}:{password}@nowhere.invalid/system");
    let error = match LibvirtSource::open(&uri, false) {
        Ok(_) => panic!("the host does not exist"),
        Err(error) => error,
    };

    let text = error.to_string();

    assert!(!text.contains(password), "{text}");
    assert!(
        text.contains("qemu+ssh://***@nowhere.invalid/system"),
        "{text}"
    );
}

#[test]
fn an_unknown_uri_is_reported_as_a_connect_error() {
    let error = match LibvirtSource::open("flurb:///nothing", false) {
        Ok(_) => panic!("connect must fail"),
        Err(error) => error,
    };
    let message = error.to_string();
    assert!(message.contains("could not connect"), "{message}");
    assert!(message.contains("flurb:///nothing"), "{message}");
}

#[test]
fn a_read_only_connection_reads_the_addresses_from_the_host() {
    // The agent is not open to a read-only connection, but the DHCP leases
    // of the host are.
    let source = LibvirtSource::open("test:///default", false).expect("open test driver");

    let addresses = source.interfaces("test").expect("the addresses");

    assert!(
        addresses
            .iter()
            .any(|address| address.interface.as_deref() == Some("testnet0")
                && address.address == "192.168.122.3"
                && address.family == Some(4)
                && address.prefix == Some(24)),
        "{addresses:?}"
    );
}

#[test]
fn a_read_write_connection_falls_back_when_the_driver_has_no_agent() {
    let source = LibvirtSource::open("test:///default", true).expect("open test driver");
    let addresses = source.interfaces("test").expect("read the host lease");
    assert_eq!(addresses.len(), 1);
    assert_eq!(addresses[0].interface.as_deref(), Some("testnet0"));
    assert_eq!(addresses[0].address, "192.168.122.3");
    assert_eq!(addresses[0].prefix, Some(24));
}
