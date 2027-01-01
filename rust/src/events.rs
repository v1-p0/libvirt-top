// ABOUTME: The libvirt events of the domains, and the thread that collects them.
// ABOUTME: The events come from libvirt's own callback, not from polling.

use std::sync::mpsc::{Receiver, Sender};
use std::thread;
use std::time::{SystemTime, UNIX_EPOCH};

use virt::connect::Connect;
use virt::error::Error as LibvirtError;

use crate::error::SourceError;
use crate::ffi;
use crate::uri;

/// One thing that happened to a domain.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Event {
    /// The host the domain is on.
    pub host: String,
    /// The domain the event is about.
    pub domain: String,
    /// What happened.
    pub kind: String,
    /// The detail of the event, when there is one worth showing.
    pub detail: Option<String>,
    /// When it happened, in milliseconds since the epoch.
    pub at_ms: u64,
}

impl Event {
    /// Whether libvirt-top logged this itself because something went wrong.
    pub fn is_error(&self) -> bool {
        self.kind == "error"
    }
}

/// A problem libvirt-top ran into, for the events panel.
pub fn error_event(host: &str, domain: &str, detail: &str, at_ms: u64) -> Event {
    Event {
        host: host.to_string(),
        domain: domain.to_string(),
        kind: "error".to_string(),
        detail: Some(detail.to_string()),
        at_ms,
    }
}

/// The name of a domain event.
pub fn event_name(event: u32) -> &'static str {
    match event {
        ffi::EVENT_DEFINED => "defined",
        ffi::EVENT_UNDEFINED => "undefined",
        ffi::EVENT_STARTED => "started",
        ffi::EVENT_SUSPENDED => "suspended",
        ffi::EVENT_RESUMED => "resumed",
        ffi::EVENT_STOPPED => "stopped",
        ffi::EVENT_SHUTDOWN => "shutdown",
        ffi::EVENT_PMSUSPENDED => "suspended (pm)",
        ffi::EVENT_CRASHED => "crashed",
        _ => "event",
    }
}

/// The detail of a domain event, when it says something useful.
pub fn event_detail(event: u32, detail: i32) -> Option<String> {
    match event {
        ffi::EVENT_SUSPENDED => Some(
            match detail {
                0 => "paused",
                1 => "migrated",
                2 => "i/o error",
                3 => "watchdog",
                4 => "restored",
                5 => "from snapshot",
                _ => return None,
            }
            .to_string(),
        ),
        ffi::EVENT_STOPPED => Some(
            match detail {
                0 => "shutdown",
                1 => "destroyed",
                2 => "crashed",
                3 => "migrated",
                4 => "saved",
                5 => "failed",
                6 => "from snapshot",
                _ => return None,
            }
            .to_string(),
        ),
        ffi::EVENT_STARTED => Some(
            match detail {
                0 => "booted",
                1 => "migrated",
                2 => "restored",
                3 => "from snapshot",
                4 => "wakeup",
                _ => return None,
            }
            .to_string(),
        ),
        _ => None,
    }
}

/// The action a watchdog took.
pub fn watchdog_action(action: i32) -> &'static str {
    match action {
        0 => "none",
        1 => "pause",
        2 => "reset",
        3 => "poweroff",
        4 => "shutdown",
        5 => "debug",
        6 => "inject nmi",
        _ => "unknown",
    }
}

/// The action libvirt took after an I/O error.
pub fn io_error_action(action: i32) -> &'static str {
    match action {
        0 => "none",
        1 => "pause",
        2 => "report",
        _ => "unknown",
    }
}

/// The phase of a graphics connection.
pub fn graphics_phase(phase: i32) -> &'static str {
    match phase {
        0 => "connected",
        1 => "initialized",
        2 => "disconnected",
        _ => "unknown",
    }
}

/// The type of a block job.
pub fn block_job_type(kind: i32) -> &'static str {
    match kind {
        0 => "unknown",
        1 => "pull",
        2 => "copy",
        3 => "commit",
        4 => "active commit",
        5 => "backup",
        _ => "job",
    }
}

/// The state a block job reached.
pub fn block_job_status(status: i32) -> &'static str {
    match status {
        0 => "done",
        1 => "failed",
        2 => "cancelled",
        3 => "ready",
        _ => "job",
    }
}

/// Why libvirt changed a disk.
pub fn disk_change_reason(reason: i32) -> &'static str {
    match reason {
        0 => "missing on start",
        1 => "dropped",
        _ => "changed",
    }
}

/// Why a tray was opened or closed.
pub fn tray_reason(reason: i32) -> &'static str {
    match reason {
        0 => "open",
        1 => "closed",
        _ => "tray",
    }
}

/// The field of the domain metadata that changed.
pub fn metadata_kind(kind: i32) -> &'static str {
    match kind {
        0 => "description",
        1 => "title",
        2 => "element",
        _ => "metadata",
    }
}

/// The state a guest agent is in.
pub fn agent_state(state: i32) -> &'static str {
    match state {
        1 => "connected",
        2 => "disconnected",
        _ => "agent",
    }
}

/// Why the guest agent changed state.
pub fn agent_reason(reason: i32) -> &'static str {
    match reason {
        0 => "unknown",
        1 => "domain started",
        2 => "channel",
        _ => "agent",
    }
}

/// Who the hypervisor reported a memory failure to.
pub fn memory_failure_recipient(recipient: i32) -> &'static str {
    match recipient {
        0 => "hypervisor",
        1 => "guest",
        _ => "memory",
    }
}

/// What was done about a memory failure.
pub fn memory_failure_action(action: i32) -> &'static str {
    match action {
        0 => "ignore",
        1 => "inject",
        2 => "fatal",
        3 => "reset",
        _ => "failure",
    }
}

/// An RTC offset in seconds, written as hours and minutes.
pub fn utc_offset(seconds: i64) -> String {
    let sign = if seconds < 0 { '-' } else { '+' };
    let seconds = seconds.abs();
    let hours = seconds / 3600;
    let minutes = (seconds % 3600) / 60;
    match (hours, minutes) {
        (0, 0) => format!("{sign}0h"),
        (0, minutes) => format!("{sign}{minutes}m"),
        (hours, 0) => format!("{sign}{hours}h"),
        (hours, minutes) => format!("{sign}{hours}h{minutes:02}m"),
    }
}

/// Collects the events of the libvirt hosts in the background.
pub struct EventSource {
    receiver: Receiver<Event>,
}

impl EventSource {
    /// Start listening for the events of every host.
    ///
    /// The event loop of libvirt is a process-wide thing, so it is registered
    /// once and then run in a thread of its own. The thread waits for the
    /// events to come, so it costs nothing while nothing happens.
    pub fn start(uris: &[String]) -> Result<Self, SourceError> {
        virt::event::event_register_default_impl()
            .map_err(|error| SourceError::Libvirt(error.to_string()))?;

        let (sender, receiver) = std::sync::mpsc::channel();
        let connections = connect_all(uris, &sender)?;
        let uris = uris.to_vec();

        thread::spawn(move || {
            // The connections have to live as long as the callbacks.
            let mut connections = connections;
            loop {
                let _alive = &connections;
                if virt::event::event_run_default_impl().is_err() {
                    // The event loop gave up; make the connections again.
                    connections = connect_all(&uris, &sender).unwrap_or_default();
                }
            }
        });

        Ok(Self { receiver })
    }

    /// Take an event if one is waiting.
    pub fn try_recv(&self) -> Option<Event> {
        self.receiver.try_recv().ok()
    }
}

/// Open the connections of the hosts and listen for their events.
fn connect_all(uris: &[String], sender: &Sender<Event>) -> Result<Vec<Connect>, SourceError> {
    let mut connections = Vec::new();
    for uri in uris {
        let conn = Connect::open_read_only(Some(uri))
            .map_err(|error| SourceError::Connect(format!("{}: {error}", uri::redact(uri))))?;
        ffi::register_domain_events(&conn, sender.clone(), uri::redact(uri))
            .map_err(libvirt_error)?;
        connections.push(conn);
    }
    Ok(connections)
}

/// The time of an event, in milliseconds since the epoch.
pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|since| since.as_millis() as u64)
        .unwrap_or(0)
}

/// Build an event from what the callback saw.
pub fn make_event(host: String, domain: String, event: u32, detail: i32) -> Event {
    make_event_from_text(
        host,
        domain,
        event_name(event).to_string(),
        event_detail(event, detail),
    )
}

/// Build an event from the text a callback worked out.
pub fn make_event_from_text(
    host: String,
    domain: String,
    kind: String,
    detail: Option<String>,
) -> Event {
    Event {
        host,
        domain,
        kind,
        detail,
        at_ms: now_ms(),
    }
}

/// The sender the callback uses, kept here so the type is in one place.
pub type EventSender = Sender<Event>;

/// A libvirt error, for the callers that need one.
pub fn libvirt_error(error: LibvirtError) -> SourceError {
    SourceError::Libvirt(error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_events_have_names() {
        assert_eq!(event_name(ffi::EVENT_STARTED), "started");
        assert_eq!(event_name(ffi::EVENT_STOPPED), "stopped");
        assert_eq!(event_name(ffi::EVENT_CRASHED), "crashed");
        assert_eq!(event_name(999), "event");
    }

    #[test]
    fn the_details_say_why() {
        assert_eq!(
            event_detail(ffi::EVENT_SUSPENDED, 0).as_deref(),
            Some("paused")
        );
        assert_eq!(
            event_detail(ffi::EVENT_SUSPENDED, 3).as_deref(),
            Some("watchdog")
        );
        assert_eq!(
            event_detail(ffi::EVENT_STOPPED, 0).as_deref(),
            Some("shutdown")
        );
        assert_eq!(
            event_detail(ffi::EVENT_STOPPED, 5).as_deref(),
            Some("failed")
        );
        assert_eq!(
            event_detail(ffi::EVENT_STOPPED, 6).as_deref(),
            Some("from snapshot")
        );
        assert_eq!(event_detail(ffi::EVENT_STOPPED, 99), None);
        assert_eq!(
            event_detail(ffi::EVENT_STARTED, 0).as_deref(),
            Some("booted")
        );
    }

    #[test]
    fn an_error_event_says_what_went_wrong() {
        let event = error_event("qemu:///system", "web-01", "the agent refused", 1234);

        assert_eq!(event.host, "qemu:///system");
        assert_eq!(event.domain, "web-01");
        assert_eq!(event.kind, "error");
        assert_eq!(event.detail.as_deref(), Some("the agent refused"));
        assert_eq!(event.at_ms, 1234);
        assert!(event.is_error());
    }

    #[test]
    fn a_libvirt_event_is_not_an_error() {
        let event = Event {
            host: "qemu:///system".to_string(),
            domain: "web-01".to_string(),
            kind: "started".to_string(),
            detail: Some("booted".to_string()),
            at_ms: 1,
        };

        assert!(!event.is_error());
    }

    #[test]
    fn the_watchdog_actions_are_named() {
        assert_eq!(watchdog_action(0), "none");
        assert_eq!(watchdog_action(1), "pause");
        assert_eq!(watchdog_action(2), "reset");
        assert_eq!(watchdog_action(3), "poweroff");
        assert_eq!(watchdog_action(4), "shutdown");
        assert_eq!(watchdog_action(5), "debug");
        assert_eq!(watchdog_action(6), "inject nmi");
        assert_eq!(watchdog_action(99), "unknown");
    }

    #[test]
    fn the_io_error_actions_are_named() {
        assert_eq!(io_error_action(0), "none");
        assert_eq!(io_error_action(1), "pause");
        assert_eq!(io_error_action(2), "report");
        assert_eq!(io_error_action(99), "unknown");
    }

    #[test]
    fn the_graphics_phases_are_named() {
        assert_eq!(graphics_phase(0), "connected");
        assert_eq!(graphics_phase(1), "initialized");
        assert_eq!(graphics_phase(2), "disconnected");
        assert_eq!(graphics_phase(99), "unknown");
    }

    #[test]
    fn the_block_jobs_are_named() {
        assert_eq!(block_job_type(1), "pull");
        assert_eq!(block_job_type(2), "copy");
        assert_eq!(block_job_type(3), "commit");
        assert_eq!(block_job_type(4), "active commit");
        assert_eq!(block_job_type(5), "backup");
        assert_eq!(block_job_type(99), "job");
        assert_eq!(block_job_status(0), "done");
        assert_eq!(block_job_status(1), "failed");
        assert_eq!(block_job_status(2), "cancelled");
        assert_eq!(block_job_status(3), "ready");
        assert_eq!(block_job_status(99), "job");
    }

    #[test]
    fn the_disk_and_tray_changes_are_named() {
        assert_eq!(disk_change_reason(0), "missing on start");
        assert_eq!(disk_change_reason(1), "dropped");
        assert_eq!(disk_change_reason(99), "changed");
        assert_eq!(tray_reason(0), "open");
        assert_eq!(tray_reason(1), "closed");
        assert_eq!(tray_reason(99), "tray");
    }

    #[test]
    fn the_metadata_change_names_the_field() {
        assert_eq!(metadata_kind(0), "description");
        assert_eq!(metadata_kind(1), "title");
        assert_eq!(metadata_kind(2), "element");
        assert_eq!(metadata_kind(99), "metadata");
    }

    #[test]
    fn the_agent_lifecycle_says_which_side() {
        assert_eq!(agent_state(1), "connected");
        assert_eq!(agent_state(2), "disconnected");
        assert_eq!(agent_state(99), "agent");
        assert_eq!(agent_reason(0), "unknown");
        assert_eq!(agent_reason(1), "domain started");
        assert_eq!(agent_reason(2), "channel");
        assert_eq!(agent_reason(99), "agent");
    }

    #[test]
    fn the_memory_failure_says_who_and_what() {
        assert_eq!(memory_failure_recipient(0), "hypervisor");
        assert_eq!(memory_failure_recipient(1), "guest");
        assert_eq!(memory_failure_recipient(99), "memory");
        assert_eq!(memory_failure_action(0), "ignore");
        assert_eq!(memory_failure_action(1), "inject");
        assert_eq!(memory_failure_action(2), "fatal");
        assert_eq!(memory_failure_action(3), "reset");
        assert_eq!(memory_failure_action(99), "failure");
    }

    #[test]
    fn the_clock_offset_is_readable() {
        assert_eq!(utc_offset(0), "+0h");
        assert_eq!(utc_offset(3600), "+1h");
        assert_eq!(utc_offset(5400), "+1h30m");
        assert_eq!(utc_offset(1800), "+30m");
        assert_eq!(utc_offset(-3600), "-1h");
        assert_eq!(utc_offset(-5400), "-1h30m");
    }

    #[test]
    fn an_event_can_carry_text_a_callback_worked_out() {
        let event = make_event_from_text(
            "qemu:///system".to_string(),
            "web-01".to_string(),
            "watchdog".to_string(),
            Some("reset".to_string()),
        );

        assert_eq!(event.kind, "watchdog");
        assert_eq!(event.detail.as_deref(), Some("reset"));
        assert!(event.at_ms > 0);
    }

    #[test]
    fn an_event_carries_the_host_the_domain_and_the_time() {
        let event = make_event(
            "qemu:///system".to_string(),
            "web-01".to_string(),
            ffi::EVENT_STARTED,
            0,
        );

        assert_eq!(event.host, "qemu:///system");
        assert_eq!(event.domain, "web-01");
        assert_eq!(event.kind, "started");
        assert_eq!(event.detail.as_deref(), Some("booted"));
        assert!(event.at_ms > 0);
    }
}
