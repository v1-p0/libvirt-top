// ABOUTME: Integration test for the libvirt events against the test driver.
// ABOUTME: The test driver fires the lifecycle and metadata events of its domain.

use std::sync::Mutex;
use std::thread::sleep;
use std::time::Duration;

use libvirt_top::actions::Action;
use libvirt_top::events::{Event, EventSource};
use libvirt_top::libvirt::LibvirtSource;
use virt::connect::Connect;
use virt::domain::Domain;

/// The test driver keeps one domain for the whole process, so the tests that
/// change it take turns.
static DRIVER: Mutex<()> = Mutex::new(());

/// Take the events that arrive within two seconds.
fn events_within_two_seconds(events: &EventSource) -> Vec<Event> {
    let mut seen = Vec::new();
    for _ in 0..40 {
        while let Some(event) = events.try_recv() {
            seen.push(event);
        }
        sleep(Duration::from_millis(50));
    }
    seen
}

#[test]
fn the_lifecycle_events_of_a_domain_arrive() {
    // The test driver has one domain of its own, which it shares between the
    // connections of a process.
    let _driver = DRIVER.lock().unwrap_or_else(|error| error.into_inner());
    let uri = "test:///default".to_string();
    let events = EventSource::start(std::slice::from_ref(&uri)).expect("the event source");
    let source = LibvirtSource::open(&uri, true).expect("the source");

    source
        .run_action("test", &Action::Shutdown)
        .expect("shut the domain down");
    source
        .run_action("test", &Action::Start)
        .expect("start the domain");

    let mut seen = Vec::new();
    for _ in 0..40 {
        if let Some(event) = events.try_recv() {
            seen.push(event);
        }
        if seen.len() >= 2 {
            break;
        }
        sleep(Duration::from_millis(50));
    }

    assert!(
        seen.iter().any(|event| event.kind == "stopped"),
        "no stopped event: {seen:?}"
    );
    assert!(
        seen.iter().any(|event| event.kind == "started"),
        "no started event: {seen:?}"
    );
    // The event says which host and which domain it is about.
    for event in &seen {
        assert_eq!(event.host, uri);
        assert_eq!(event.domain, "test");
    }
}

#[test]
fn the_other_events_of_a_domain_arrive() {
    let _driver = DRIVER.lock().unwrap_or_else(|error| error.into_inner());
    let uri = "test:///default".to_string();
    let events = EventSource::start(std::slice::from_ref(&uri)).expect("the event source");
    let conn = Connect::open(Some(&uri)).expect("the connection");
    let domain = Domain::lookup_by_name(&conn, "test").expect("the domain");

    domain
        .set_metadata(
            virt::sys::VIR_DOMAIN_METADATA_DESCRIPTION as i32,
            Some("the events test"),
            None,
            None,
            0,
        )
        .expect("set the metadata");

    let seen = events_within_two_seconds(&events);
    let metadata = seen
        .iter()
        .find(|event| event.kind == "metadata")
        .unwrap_or_else(|| panic!("no metadata event: {seen:?}"));
    assert_eq!(metadata.host, uri);
    assert_eq!(metadata.domain, "test");
    assert_eq!(metadata.detail.as_deref(), Some("description"));
}
