// ABOUTME: Integration test of the connect command with a stand-in for remote-viewer.
// ABOUTME: Checks which display the viewer is asked to open for the user's choice.

mod pty;

use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};

use expectrl::{Eof, Expect};

/// A directory with a `remote-viewer` that writes its arguments to a file,
/// then ends with `status`.
fn viewer_directory(name: &str, status: u8) -> PathBuf {
    let directory =
        std::env::temp_dir().join(format!("libvirt-top-viewer-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&directory).expect("make the directory");
    let program = directory.join("remote-viewer");
    std::fs::write(
        &program,
        format!(
            "#!/bin/sh\nprintf '%s\\n' \"$@\" > '{0}/part'\nmv '{0}/part' '{0}/arguments'\nexit {status}\n",
            directory.display()
        ),
    )
    .expect("write the stand-in");
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755))
        .expect("make it a program");
    directory
}

/// Start the TUI with that directory first in the PATH, press `keys` in the
/// connect popup and return the session.
fn connect(directory: &std::path::Path, keys: &str) -> expectrl::session::OsSession {
    let mut command = Command::new("sh");
    command.args([
        "-c",
        &format!(
            "read -r _; stty rows 44 cols 188; PATH='{0}':\"$PATH\" exec {1} --rw -c test://{2} -d 100 --config '{0}/config.toml'",
            directory.display(),
            env!("CARGO_BIN_EXE_libvirt-top"),
            concat!(env!("CARGO_MANIFEST_DIR"), "/../tests/fixtures/displays.xml"),
        ),
    ]);
    let mut session = pty::spawn(command);
    session.set_expect_timeout(Some(Duration::from_secs(10)));
    session.expect("desktop").expect("the domain is selected");
    session.send("c").expect("connect to the domain");
    session.expect("serial").expect("the popup is drawn");
    session.send(keys).expect("pick a target");
    session
}

/// The arguments the stand-in was started with.
fn arguments(directory: &std::path::Path) -> Vec<String> {
    let path = directory.join("arguments");
    let start = Instant::now();
    while !path.exists() {
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "the viewer was not started"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    std::fs::read_to_string(path)
        .expect("read the arguments")
        .lines()
        .map(str::to_string)
        .collect()
}

#[test]
fn the_viewer_opens_the_display_the_user_picks() {
    for (name, keys, address) in [
        ("vnc", "\r", "vnc://127.0.0.1:5900"),
        ("spice", "j\r", "spice://127.0.0.1:5901"),
    ] {
        let directory = viewer_directory(name, 0);
        let mut session = connect(&directory, keys);

        assert_eq!(arguments(&directory), ["--title=desktop", "--", address]);

        session.send("q").expect("send the quit key");
        session.expect(Eof).expect("libvirt-top exits");
        std::fs::remove_dir_all(directory).expect("remove the directory");
    }
}

#[test]
fn a_viewer_that_fails_is_reported() {
    let directory = viewer_directory("fails", 3);
    let mut session = connect(&directory, "\r");

    session
        .expect("vnc://127.0.0.1:5900:")
        .expect("the popup says which viewer failed");

    session.send("h").expect("close the popup");
    session.send("q").expect("send the quit key");
    session.expect(Eof).expect("libvirt-top exits");
    std::fs::remove_dir_all(directory).expect("remove the directory");
}
