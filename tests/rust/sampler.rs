// ABOUTME: Integration test for the sampler thread against libvirt's test driver.
// ABOUTME: The sampler collects samples in the background and sends them over a channel.

use std::collections::HashSet;
use std::time::{Duration, Instant};

use libvirt_top::actions::Action;
use libvirt_top::model::{Answer, Message, Request, Samplers};

/// The samplers of one host.
fn samplers(uri: &str, read_write: bool) -> Samplers {
    Samplers::start(
        &[uri.to_string()],
        read_write,
        Duration::from_millis(100),
        None,
    )
}

#[test]
fn the_sampler_sends_samples_of_the_test_driver() {
    let samplers = samplers("test:///default", false);

    let message = samplers
        .recv_timeout(Duration::from_secs(10))
        .expect("a message from the sampler");

    match message {
        Message::Sample(sample) => {
            assert_eq!(sample.domains.len(), 1);
            assert_eq!(sample.domains[0].name, "test");
            assert_eq!(sample.domains[0].vcpus, 2);
        }
        Message::Failed(error) => panic!("the sampler failed: {error}"),
        Message::Answer(Answer::ActionDone { label, result, .. }) => {
            panic!("unexpected action: {label} {result:?}")
        }
        Message::Answer(Answer::Xml { .. }) => panic!("unexpected xml"),
        Message::Answer(Answer::Guest { .. }) => panic!("unexpected guest"),
        Message::Answer(Answer::Interfaces { .. }) => panic!("unexpected interfaces"),
        Message::Answer(Answer::MemInfo { .. }) => panic!("unexpected meminfo"),
        Message::Answer(Answer::Targets { .. }) => panic!("unexpected targets"),
    }
}

#[test]
fn an_action_is_run_and_reported_back() {
    let samplers = samplers("test:///default", true);

    samplers.request(Request::Action {
        action: Action::SetStatsPeriod(10),
        host: "test:///default".to_string(),
        domain: "test".to_string(),
    });

    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    loop {
        let message = samplers
            .recv_timeout(deadline.saturating_duration_since(std::time::Instant::now()))
            .expect("a message from the sampler");
        match message {
            Message::Answer(Answer::Guest { .. })
            | Message::Answer(Answer::Interfaces { .. })
            | Message::Answer(Answer::Targets { .. })
            | Message::Answer(Answer::MemInfo { .. }) => {
                continue;
            }
            Message::Answer(Answer::ActionDone { label, result, .. }) => {
                assert_eq!(label, "set stats period 10s");
                // The test driver takes the call, even though it has no
                // balloon device to report.
                assert!(result.is_ok(), "the action failed: {result:?}");
                return;
            }
            Message::Sample(_) | Message::Failed(_) | Message::Answer(Answer::Xml { .. }) => {
                continue;
            }
        }
    }
}

#[test]
fn an_action_on_a_domain_that_is_gone_fails() {
    let samplers = samplers("test:///default", true);

    samplers.request(Request::Action {
        action: Action::SetStatsPeriod(10),
        host: "test:///default".to_string(),
        domain: "nowhere".to_string(),
    });

    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    loop {
        let message = samplers
            .recv_timeout(deadline.saturating_duration_since(std::time::Instant::now()))
            .expect("a message from the sampler");
        match message {
            Message::Answer(Answer::Guest { .. })
            | Message::Answer(Answer::Interfaces { .. })
            | Message::Answer(Answer::Targets { .. })
            | Message::Answer(Answer::MemInfo { .. }) => {
                continue;
            }
            Message::Answer(Answer::ActionDone { result, .. }) => {
                assert!(result.is_err(), "the action should have failed");
                return;
            }
            Message::Sample(_) | Message::Failed(_) | Message::Answer(Answer::Xml { .. }) => {
                continue;
            }
        }
    }
}

#[test]
fn a_bad_uri_is_reported_by_the_sampler() {
    let samplers = samplers("flurb:///nothing", false);

    let message = samplers
        .recv_timeout(Duration::from_secs(10))
        .expect("a message from the sampler");

    match message {
        Message::Failed(error) => assert!(error.contains("could not connect"), "{error}"),
        Message::Sample(sample) => panic!("unexpected sample: {sample:?}"),
        Message::Answer(Answer::ActionDone { label, result, .. }) => {
            panic!("unexpected action: {label} {result:?}")
        }
        Message::Answer(Answer::Xml { .. }) => panic!("unexpected xml"),
        Message::Answer(Answer::Guest { .. }) => panic!("unexpected guest"),
        Message::Answer(Answer::Interfaces { .. }) => panic!("unexpected interfaces"),
        Message::Answer(Answer::MemInfo { .. }) => panic!("unexpected meminfo"),
        Message::Answer(Answer::Targets { .. }) => panic!("unexpected targets"),
    }
}

#[test]
fn two_hosts_are_sampled_at_once() {
    let samplers = Samplers::start(
        &["test:///default".to_string(), "test:///default".to_string()],
        false,
        Duration::from_millis(100),
        None,
    );

    let first = samplers
        .recv_timeout(Duration::from_secs(10))
        .expect("a message from the first host");
    let second = samplers
        .recv_timeout(Duration::from_secs(10))
        .expect("a message from the second host");

    assert!(matches!(first, Message::Sample(_)));
    assert!(matches!(second, Message::Sample(_)));
}

#[test]
fn connections_with_the_same_redacted_uri_get_distinct_requests() {
    let samplers = Samplers::start(
        &[
            "test://fixture-first@/default".to_string(),
            "test://fixture-second@/default".to_string(),
        ],
        false,
        Duration::from_millis(100),
        None,
    );

    let deadline = Instant::now() + Duration::from_secs(3);
    let mut hosts = HashSet::new();
    while hosts.len() < 2 {
        match samplers.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            Some(Message::Sample(sample)) if Instant::now() < deadline => {
                hosts.insert(sample.host.uri);
            }
            other => panic!("expected two distinct connections, got {hosts:?}: {other:?}"),
        }
    }
    assert_eq!(
        hosts,
        HashSet::from([
            "test://***@/default [1]".to_string(),
            "test://***@/default [2]".to_string(),
        ])
    );

    let mut replies = HashSet::new();
    for host in &hosts {
        samplers.request(Request::Xml {
            host: host.clone(),
            domain: "test".to_string(),
        });
    }
    let deadline = Instant::now() + Duration::from_secs(3);
    while replies.len() < 2 {
        match samplers.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            Some(Message::Answer(Answer::Xml { host, xml, .. })) => {
                assert!(xml.unwrap().contains("<name>test</name>"));
                replies.insert(host);
            }
            Some(Message::Sample(_)) if Instant::now() < deadline => {}
            other => panic!("expected XML from both connections, got {replies:?}: {other:?}"),
        }
    }
    assert_eq!(replies, hosts);
}
