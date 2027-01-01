// ABOUTME: Host end-to-end test against a real libvirt/QEMU host.
// ABOUTME: Needs LIBVIRT_TOP_E2E_URI, so it is run by make e2e-host and not by cargo test.

mod pty;

use std::process::Command;
use std::time::Duration;

use expectrl::{Eof, Expect, Regex};

#[test]
#[ignore = "needs a real libvirt host; run it with make e2e-host"]
fn headless_report_works_against_a_real_host() {
    let uri =
        std::env::var("LIBVIRT_TOP_E2E_URI").expect("LIBVIRT_TOP_E2E_URI is set for this test");
    assert!(!uri.is_empty(), "LIBVIRT_TOP_E2E_URI is empty");

    let output = Command::new(env!("CARGO_BIN_EXE_libvirt-top"))
        .args(["-c", &uri, "--once", "--json", "-d", "500"])
        .output()
        .expect("failed to run libvirt-top");

    // The URI may carry credentials, so it never appears in a message.
    assert!(
        output.status.success(),
        "libvirt-top failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let json: serde_json::Value =
        serde_json::from_slice(&output.stdout).expect("stdout is valid JSON");
    assert!(
        json["host"]["cpus"].as_u64().unwrap_or(0) > 0,
        "the host reports no CPUs: {json}"
    );
    assert!(
        json["errors"].is_array(),
        "the sample has no errors list: {json}"
    );

    // The URI in the report has no credentials in it.
    let reported = json["host"]["uri"].as_str().unwrap_or_default();
    assert!(
        !reported.contains('@'),
        "the report shows the credentials of the URI: {reported}"
    );

    let domains = json["domains"].as_array().expect("domains is an array");
    for domain in domains {
        assert!(
            domain["name"].is_string(),
            "domain without a name: {domain}"
        );
        assert!(
            domain["state"].is_string(),
            "domain without a state: {domain}"
        );
        assert!(
            domain["vcpus"].as_u64().is_some(),
            "domain without vCPUs: {domain}"
        );
    }
}

#[test]
#[ignore = "needs a real libvirt host; run it with make e2e-host"]
fn the_containers_of_this_host_are_listed_without_a_uri() {
    // Only a host with containers can show them.
    if std::env::var("LIBVIRT_TOP_E2E_URI").as_deref() != Ok("lxc:///system") {
        eprintln!("skipped: LIBVIRT_TOP_E2E_URI is not lxc:///system");
        return;
    }
    let config =
        std::env::temp_dir().join(format!("libvirt-top-e2e-default-{}", std::process::id()));
    let _ = std::fs::remove_file(&config);

    let output = Command::new(env!("CARGO_BIN_EXE_libvirt-top"))
        .args(["--once", "--json", "-d", "500", "--config"])
        .arg(&config)
        .output()
        .expect("failed to run libvirt-top");
    let _ = std::fs::remove_file(&config);
    assert!(
        output.status.success(),
        "libvirt-top failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let hosts: Vec<serde_json::Value> = String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(|line| serde_json::from_str(line).expect("a line is valid JSON"))
        .collect();
    assert_eq!(hosts.len(), 2, "the VMs and the containers: {hosts:?}");
    assert_eq!(hosts[0]["host"]["uri"], "qemu:///system");
    assert_eq!(hosts[1]["host"]["uri"], "lxc:///system");

    let running = hosts[1]["domains"]
        .as_array()
        .and_then(|domains| domains.iter().find(|domain| domain["state"] == "running"))
        .expect("the host has a running container");
    assert_eq!(running["kind"], "container");
    for number in [
        &running["memory"]["used_bytes"],
        &running["memory"]["cache_bytes"],
        &running["cpu"]["percent"],
        &running["cgroup"]["swap_bytes"],
    ] {
        assert!(number.is_number(), "a number is missing: {running}");
    }
    assert!(
        running["net"]["rx_bytes"].as_u64().unwrap_or(0) > 0,
        "the container received nothing: {running}"
    );
}

#[test]
#[ignore = "needs a real libvirt host; run it with make e2e-host"]
fn a_read_only_tui_shows_the_address_of_a_running_vm() {
    let uri =
        std::env::var("LIBVIRT_TOP_E2E_URI").expect("LIBVIRT_TOP_E2E_URI is set for this test");
    let binary = env!("CARGO_BIN_EXE_libvirt-top");

    // LIBVIRT_TOP_E2E_DOMAIN names the VM, and the first running VM of the host
    // stands in for it when it is not set. The VM needs an address the host
    // leased or saw in its ARP table.
    let domain = std::env::var("LIBVIRT_TOP_E2E_DOMAIN").unwrap_or_else(|_| {
        let output = Command::new(binary)
            .args(["-c", &uri, "--once", "--json", "-d", "500"])
            .output()
            .expect("failed to run libvirt-top");
        let json: serde_json::Value =
            serde_json::from_slice(&output.stdout).expect("stdout is valid JSON");
        json["domains"]
            .as_array()
            .and_then(|domains| {
                domains
                    .iter()
                    .find(|domain| domain["state"] == "running")
                    .and_then(|domain| domain["name"].as_str())
                    .map(str::to_string)
            })
            .expect("the host has a running VM")
    });
    check_addresses(binary, &uri, &domain, false);
    // A write-capable connection can require interactive authentication.
    if std::env::var("LIBVIRT_TOP_E2E_RW").as_deref() == Ok("1") {
        check_addresses(binary, &uri, &domain, true);
    }
}

fn check_addresses(binary: &str, uri: &str, domain: &str, read_write: bool) {
    let config =
        std::env::temp_dir().join(format!("libvirt-top-e2e-address-{}", std::process::id()));
    let _ = std::fs::remove_file(&config);

    // Large enough for the devices panel to have the address over the MAC.
    let mut command = Command::new("sh");
    command
        .args([
            "-c",
            r#"read -r _; stty rows 44 cols 188; exec "$@""#,
            "sh",
            binary,
            "-c",
            uri,
            "-d",
            "500",
            "--config",
        ])
        .arg(config);
    if read_write {
        command.arg("--rw");
    }
    let mut session = pty::spawn(command);
    session.set_expect_timeout(Some(Duration::from_secs(20)));

    let mode = if read_write {
        "read-write"
    } else {
        "read-only"
    };
    session.expect(mode).expect("the requested connection mode");
    // The filter leaves the VM alone in the list, so it is the selected one.
    session
        .send(format!("/{domain}\r"))
        .expect("filter the list");
    // Ratatui writes only the cells that changed, so an address drawn where
    // the MAC was can reach the terminal in pieces. A forced redraw writes
    // the whole screen, and is asked for until the address has come.
    session.set_expect_timeout(Some(Duration::from_secs(1)));
    // A mixed DHCP and static setup can require every expected address,
    // including the ARP address whose prefix is unknown.
    let mut expected = vec![r"\d+\.\d+\.\d+\.\d+/\d+".to_string()];
    if let Ok(ips) = std::env::var("LIBVIRT_TOP_E2E_IPS") {
        for ip in ips.split(',') {
            let ip: std::net::Ipv4Addr = ip.trim().parse().expect("expected an IPv4 address");
            expected.push(format!(
                r"(^|[^0-9.]){}/",
                ip.to_string().replace('.', r"\.")
            ));
        }
    }
    for pattern in expected {
        let shown = (0..20).any(|_| {
            session.send("f").expect("force a redraw");
            session.expect(Regex(&pattern)).is_ok()
        });
        assert!(
            shown,
            "{mode} devices panel for {domain} should match {pattern}"
        );
    }

    session.set_expect_timeout(Some(Duration::from_secs(20)));
    session.send("q").expect("send the quit key");
    session.expect(Eof).expect("libvirt-top exits");
}
