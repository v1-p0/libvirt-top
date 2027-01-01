// ABOUTME: Integration and end-to-end tests for libvirt-top's command line.
// ABOUTME: Checks the library version and spawns the real binary.

use std::process::Command;

/// Run the real binary and return its output, failing on a non-zero exit.
fn run(args: &[&str]) -> std::process::Output {
    let output = Command::new(env!("CARGO_BIN_EXE_libvirt-top"))
        .args(args)
        .output()
        .expect("failed to run libvirt-top");
    assert!(
        output.status.success(),
        "libvirt-top {args:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    output
}

/// A configuration file path in the temporary directory, unique per test.
fn temp_config(name: &str) -> String {
    let path = std::env::temp_dir().join(format!("libvirt-top-e2e-{name}-{}", std::process::id()));
    let _ = std::fs::remove_file(&path);
    path.to_string_lossy().into_owned()
}

/// Run the real binary with its own configuration file.
fn run_configured(args: &[&str], config: &str) -> std::process::Output {
    let output = Command::new(env!("CARGO_BIN_EXE_libvirt-top"))
        .args(args)
        .args(["--config", config])
        .output()
        .expect("failed to run libvirt-top");
    assert!(
        output.status.success(),
        "libvirt-top {args:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    output
}

#[test]
fn library_exposes_the_package_version() {
    assert_eq!(libvirt_top::VERSION, env!("CARGO_PKG_VERSION"));
}

#[test]
fn guest_meminfo_needs_read_write() {
    let config = temp_config("meminfo-rw");
    let output = Command::new(env!("CARGO_BIN_EXE_libvirt-top"))
        .args(["--guest-meminfo", "--config", &config])
        .output()
        .expect("failed to run libvirt-top");

    assert!(!output.status.success());
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(
        error.contains("guest_meminfo needs a read-write connection"),
        "{error}"
    );
}

#[test]
fn guest_meminfo_from_the_config_needs_read_write_too() {
    let config = temp_config("meminfo-config");
    std::fs::write(&config, "guest_meminfo = true\n").expect("write config");
    let output = Command::new(env!("CARGO_BIN_EXE_libvirt-top"))
        .args(["--config", &config])
        .output()
        .expect("failed to run libvirt-top");

    assert!(!output.status.success());
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(
        error.contains("guest_meminfo needs a read-write connection"),
        "{error}"
    );
}

#[test]
fn guest_meminfo_only_works_in_the_tui() {
    let config = temp_config("meminfo-tui");
    let output = Command::new(env!("CARGO_BIN_EXE_libvirt-top"))
        .args(["--rw", "--guest-meminfo", "--once", "--config", &config])
        .output()
        .expect("failed to run libvirt-top");

    assert!(!output.status.success());
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(
        error.contains("guest_meminfo only works in the TUI"),
        "{error}"
    );
}

#[test]
fn version_flag_prints_name_and_version() {
    let output = run(&["--version"]);

    assert_eq!(
        String::from_utf8_lossy(&output.stdout).trim(),
        format!("libvirt-top {}", libvirt_top::VERSION)
    );
}

#[test]
fn once_json_lists_domains_from_the_test_driver() {
    let config = temp_config("once-json");
    let output = run_configured(
        &["-c", "test:///default", "--once", "--json", "-d", "1"],
        &config,
    );

    let json: serde_json::Value =
        serde_json::from_slice(&output.stdout).expect("stdout is valid JSON");
    assert_eq!(json["host"]["uri"], "test:///default");

    let domains = json["domains"].as_array().expect("domains is an array");
    assert_eq!(domains.len(), 1);
    assert_eq!(domains[0]["name"], "test");
    assert_eq!(domains[0]["state"], "running");
    assert_eq!(domains[0]["vcpus"], 2);
    assert_eq!(
        domains[0]["memory"]["max_bytes"],
        8_u64 * 1024 * 1024 * 1024
    );
    assert!(domains[0]["disk"]["read_per_s"].is_number());
    assert!(domains[0]["net"]["rx_per_s"].is_number());
}

#[test]
fn once_json_matches_the_snapshot() {
    let config = temp_config("snapshot");
    let output = run_configured(
        &["-c", "test:///default", "--once", "--json", "-d", "1"],
        &config,
    );
    let json: serde_json::Value =
        serde_json::from_slice(&output.stdout).expect("stdout is valid JSON");

    insta::assert_json_snapshot!(json, {
        ".at_ms" => 0,
        ".interval_ms" => 0,
        ".domains[].cpu.time_ns" => 0,
        ".domains[].cpu.percent" => 0.0,
        // The numbers of the machine the test runs on.
        ".host.memory_bytes" => 0,
        ".host.available_bytes" => 0,
        ".host.cpu_percent" => 0.0,
        ".host.memory_overcommit" => 0.0,
        ".host.ksm_shared_bytes" => 0,
        ".host.hugepages_total" => 0,
        ".host.hugepages_free" => 0,
    });
}

#[test]
fn once_table_prints_a_row_per_domain() {
    let config = temp_config("table");
    let output = run_configured(&["-c", "test:///default", "--once", "-d", "1"], &config);
    let text = String::from_utf8_lossy(&output.stdout);

    assert!(text.contains("NAME"), "{text}");
    assert!(!text.contains("SWAP"), "there is no SWAP column: {text}");
    assert!(text.contains("DISK R/W"), "{text}");
    assert!(text.contains("NET RX/TX"), "{text}");
    assert!(text.contains("test"), "{text}");
    assert!(text.contains("running"), "{text}");
    assert!(text.contains("8.0 GiB"), "{text}");
}

#[test]
fn the_config_file_is_written_on_the_first_run() {
    let config = temp_config("written");
    let output = run_configured(&["-c", "test:///default", "--once", "-d", "1"], &config);
    assert!(output.status.success());

    let text = std::fs::read_to_string(&config).expect("the config file was written");
    assert!(text.contains("interval_ms = 1000"), "{text}");
    assert!(text.contains("[keymap]"), "{text}");
}

#[test]
fn the_prometheus_output_has_the_metrics() {
    let config = temp_config("prometheus");
    let output = run_configured(
        &["-c", "test:///default", "--prometheus", "-d", "1"],
        &config,
    );
    let text = String::from_utf8_lossy(&output.stdout);

    assert!(
        text.contains("# TYPE libvirt_top_host_cpus gauge"),
        "{text}"
    );
    assert!(
        text.contains("libvirt_top_domain_vcpus{host=\"test:///default\",domain=\"test\"} 2"),
        "{text}"
    );
}

#[test]
fn credentials_never_reach_the_output() {
    let config = temp_config("credentials");
    let recording = std::env::temp_dir().join(format!(
        "libvirt-top-e2e-credentials-recording-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_file(&recording);
    let uri = "test://user:secret@/default";
    let redacted = "test://***@/default";

    let json = run_configured(&["-c", uri, "--once", "--json", "-d", "1"], &config);
    let json_text = String::from_utf8_lossy(&json.stdout);
    assert!(!json_text.contains("secret"), "{json_text}");
    assert!(json_text.contains(redacted), "{json_text}");

    let prometheus = run_configured(&["-c", uri, "--prometheus", "-d", "1"], &config);
    let prometheus_text = String::from_utf8_lossy(&prometheus.stdout);
    assert!(!prometheus_text.contains("secret"), "{prometheus_text}");
    assert!(prometheus_text.contains(redacted), "{prometheus_text}");

    let table = run_configured(
        &[
            "-c",
            uri,
            "--once",
            "-d",
            "1",
            "--record",
            &recording.to_string_lossy(),
        ],
        &config,
    );
    let table_text = String::from_utf8_lossy(&table.stdout);
    assert!(!table_text.contains("secret"), "{table_text}");
    assert!(table_text.contains(redacted), "{table_text}");

    for output in [&json, &prometheus, &table] {
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(!stderr.contains("secret"), "{stderr}");
    }

    let recorded = std::fs::read_to_string(&recording).expect("the recording was written");
    assert!(!recorded.contains("secret"), "{recorded}");
    assert!(recorded.contains(redacted), "{recorded}");

    let _ = std::fs::remove_file(&recording);
}

#[test]
fn a_recording_can_be_replayed() {
    let config = temp_config("record");
    let recording =
        std::env::temp_dir().join(format!("libvirt-top-e2e-recording-{}", std::process::id()));
    let _ = std::fs::remove_file(&recording);

    let output = run_configured(
        &[
            "-c",
            "test:///default",
            "--once",
            "--json",
            "-d",
            "1",
            "--record",
            &recording.to_string_lossy(),
        ],
        &config,
    );
    let recorded: serde_json::Value =
        serde_json::from_slice(&output.stdout).expect("stdout is valid JSON");

    let replay = Command::new(env!("CARGO_BIN_EXE_libvirt-top"))
        .args([
            "--once",
            "--json",
            "--replay",
            &recording.to_string_lossy(),
            "--config",
            &config,
        ])
        .output()
        .expect("failed to run libvirt-top");
    assert!(
        replay.status.success(),
        "the replay failed: {}",
        String::from_utf8_lossy(&replay.stderr)
    );

    let replayed: serde_json::Value =
        serde_json::from_slice(&replay.stdout).expect("stdout is valid JSON");
    assert_eq!(replayed["domains"], recorded["domains"]);

    let _ = std::fs::remove_file(&recording);
}

#[test]
fn a_second_capture_preserves_the_existing_recording() {
    let config = temp_config("record-refusal-config");
    let recording = temp_config("record-refusal-jsonl");
    let args = [
        "-c",
        "test:///default",
        "--once",
        "--json",
        "-d",
        "1",
        "--record",
        &recording,
    ];
    run_configured(&args, &config);
    let original = std::fs::read(&recording).expect("read the first capture");

    let second = Command::new(env!("CARGO_BIN_EXE_libvirt-top"))
        .args(args)
        .args(["--config", &config])
        .output()
        .expect("run a second capture");
    let saved = std::fs::read(&recording).expect("read the saved recording");
    std::fs::remove_file(&recording).expect("remove fixture recording");
    std::fs::remove_file(&config).expect("remove fixture configuration");

    let stderr = String::from_utf8_lossy(&second.stderr);
    assert!(
        !second.status.success(),
        "second capture succeeded: {stderr}"
    );
    assert!(second.stdout.is_empty());
    assert!(
        stderr.contains(&recording) && stderr.contains("exists"),
        "{stderr}"
    );
    assert_eq!(saved, original);
}

#[test]
fn an_incident_report_keeps_an_early_spike_in_the_selected_interval() {
    let config = temp_config("incident-recording");
    let recorded = run_configured(&["--json", "-c", "test:///default", "-d", "1"], &config);
    let mut sample: serde_json::Value = serde_json::from_slice(&recorded.stdout).expect("sample");
    let recording = temp_config("incident-jsonl");
    let mut lines = vec![r#"{"version":1,"tool":"libvirt-top"}"#.to_string()];
    for (at, cpu, swap, pressure) in [
        (0, 90.0, 0, 80.0),
        (1000, 65.0, 4096, 9.0),
        (2000, 3.0, 4096, 3.0),
    ] {
        sample["at_ms"] = at.into();
        sample["interval_ms"] = 1000.into();
        sample["domains"][0]["cpu"]["percent"] = cpu.into();
        sample["domains"][0]["memory"]["swap_in_bytes"] = swap.into();
        sample["domains"][0]["memory"]["swap_out_bytes"] = 0.into();
        sample["domains"][0]["cgroup"]["pressure"]["memory"] = serde_json::json!([pressure, 0.0]);
        lines.push(sample.to_string());
    }
    std::fs::write(&recording, lines.join("\n")).expect("write recording");

    let result = run(&[
        "--incident-report",
        "--replay",
        &recording,
        "--from-ms",
        "1000",
        "--json",
    ]);
    assert!(result.status.success());
    let report: serde_json::Value = serde_json::from_slice(&result.stdout).expect("report");
    let cpu = &report["cpu"][0];
    assert_eq!(cpu["host"], "test:///default");
    assert_eq!(cpu["peak"]["value"], 65.0);
    assert_eq!(cpu["peak"]["at_ms"], 1000);
    assert_eq!(cpu["observations"], 2);
    assert_eq!(report["swap"][0]["peak"]["value"], 4096.0);
    assert_eq!(report["swap"][0]["peak"]["at_ms"], 1000);
    assert_eq!(report["swap"][0]["observations"], 2);
    assert_eq!(report["memory"][0]["mean"], 6.0);
    assert_eq!(report["memory"][0]["peak"]["at_ms"], 1000);

    let _ = std::fs::remove_file(recording);
    let _ = std::fs::remove_file(config);
}

#[test]
fn a_replay_of_several_hosts_prints_one_line_per_host() {
    let config = temp_config("replay-hosts");
    let recording = std::env::temp_dir().join(format!(
        "libvirt-top-e2e-replay-hosts-recording-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_file(&recording);

    let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../tests/fixtures/three-domains.xml")
        .canonicalize()
        .expect("the fixture exists");
    let fixture_uri = format!("test://{}", fixture.display());

    run_configured(
        &[
            "-c",
            "test:///default",
            "-c",
            &fixture_uri,
            "--once",
            "--json",
            "-d",
            "1",
            "--record",
            &recording.to_string_lossy(),
        ],
        &config,
    );

    let replay = Command::new(env!("CARGO_BIN_EXE_libvirt-top"))
        .args([
            "--once",
            "--json",
            "--replay",
            &recording.to_string_lossy(),
            "--config",
            &config,
        ])
        .output()
        .expect("failed to run libvirt-top");
    assert!(
        replay.status.success(),
        "the replay failed: {}",
        String::from_utf8_lossy(&replay.stderr)
    );

    let lines: Vec<serde_json::Value> = String::from_utf8_lossy(&replay.stdout)
        .lines()
        .map(|line| serde_json::from_str(line).expect("each line is a sample"))
        .collect();
    let hosts: Vec<&str> = lines
        .iter()
        .map(|sample| sample["host"]["uri"].as_str().expect("the host has a URI"))
        .collect();

    assert_eq!(hosts, ["test:///default", fixture_uri.as_str()]);

    let _ = std::fs::remove_file(&recording);
}

#[test]
fn replay_keeps_connections_whose_redacted_uris_match() {
    let config = temp_config("record-matching-uris-config");
    let recording = temp_config("record-matching-uris-jsonl");
    run_configured(
        &[
            "-c",
            "test://fixture-first@/default",
            "-c",
            "test://fixture-second@/default",
            "--once",
            "-d",
            "1",
            "--record",
            &recording,
        ],
        &config,
    );
    let replay = run_configured(&["--once", "--json", "--replay", &recording], &config);
    std::fs::remove_file(recording).expect("remove the recording fixture");
    std::fs::remove_file(config).expect("remove the configuration fixture");

    let labels: Vec<String> = String::from_utf8_lossy(&replay.stdout)
        .lines()
        .map(|line| {
            let sample: serde_json::Value =
                serde_json::from_str(line).expect("each line is a sample");
            sample["host"]["uri"]
                .as_str()
                .expect("the sample has a host")
                .to_string()
        })
        .collect();
    assert_eq!(
        labels,
        ["test://***@/default [1]", "test://***@/default [2]"]
    );
}

#[test]
fn a_bad_uri_exits_non_zero() {
    let config = temp_config("bad-uri");
    let output = Command::new(env!("CARGO_BIN_EXE_libvirt-top"))
        .args(["-c", "flurb:///nothing", "--once", "--config", &config])
        .output()
        .expect("failed to run libvirt-top");

    assert_eq!(output.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("libvirt-top:"),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn a_recorded_container_is_reported_as_one() {
    let config = temp_config("container-config");
    let recording = temp_config("container-jsonl");
    run_configured(
        &[
            "-c",
            "test:///default",
            "--once",
            "-d",
            "1",
            "--record",
            &recording,
        ],
        &config,
    );
    // CI has no LXC host, so the VM of the test driver is recorded as one.
    let text = std::fs::read_to_string(&recording).expect("read the recording");
    assert!(text.contains(r#""kind":"vm""#), "{text}");
    std::fs::write(
        &recording,
        text.replace(r#""kind":"vm""#, r#""kind":"container""#),
    )
    .expect("write the recording");

    let json = run_configured(&["--once", "--json", "--replay", &recording], &config);
    let json: serde_json::Value = serde_json::from_slice(&json.stdout).expect("valid JSON");
    assert_eq!(json["domains"][0]["kind"], "container");

    let table = run_configured(&["--once", "--replay", &recording], &config);
    let table = String::from_utf8_lossy(&table.stdout);
    assert!(table.contains("test ct"), "{table}");

    let _ = std::fs::remove_file(&recording);
}

#[test]
fn the_report_tells_the_operating_system_of_a_stopped_vm() {
    let config = temp_config("guest-systems");
    let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../tests/fixtures/guest-systems.xml")
        .canonicalize()
        .expect("the fixture exists");
    let uri = format!("test://{}", fixture.display());
    let output = run_configured(&["-c", &uri, "--once", "--json", "-d", "1"], &config);
    let json: serde_json::Value =
        serde_json::from_slice(&output.stdout).expect("stdout is valid JSON");

    let systems: std::collections::BTreeMap<&str, &serde_json::Value> = json["domains"]
        .as_array()
        .expect("the domains")
        .iter()
        .map(|domain| (domain["name"].as_str().expect("a name"), &domain["os"]))
        .collect();
    assert_eq!(systems["desk"], "windows");
    assert_eq!(systems["web"], "linux");
    assert_eq!(systems["macos"], "macos");
    assert!(systems["plain"].is_null());
}
