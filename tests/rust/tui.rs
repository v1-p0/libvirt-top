// ABOUTME: End-to-end test of the TUI, driven through a pseudo terminal.
// ABOUTME: Starts the real binary, sends keys and checks what appears on the screen.

mod pty;

use std::process::Command;
use std::time::Duration;

use expectrl::process::unix::WaitStatus;
use expectrl::{Eof, Expect};

/// A configuration file path in the temporary directory, unique per test.
fn temp_config(name: &str) -> String {
    let path = std::env::temp_dir().join(format!("libvirt-top-pty-{name}-{}", std::process::id()));
    let _ = std::fs::remove_file(&path);
    path.to_string_lossy().into_owned()
}

#[test]
fn the_tui_shows_the_vm_list_and_quits() {
    let config = temp_config("tui");
    let binary = env!("CARGO_BIN_EXE_libvirt-top");

    // The pseudo terminal starts without a size, so set one before the TUI
    // takes over the screen.
    let mut command = Command::new("sh");
    command.args([
        "-c",
        &format!(
            "read -r _; stty rows 24 cols 120; exec {binary} -c test:///default -d 100 --config {config}"
        ),
    ]);

    let mut session = pty::spawn(command);
    session.set_expect_timeout(Some(Duration::from_secs(20)));

    // The first frame has the panels but no domains yet; the second frame
    // adds the VM list.
    session
        .expect("read-only")
        .expect("the header shows the connection mode");
    session.expect("VMs").expect("the VM list is drawn");
    session.expect("test").expect("the test domain is listed");

    session.send_line("q").expect("send the quit key");
    session.expect(Eof).expect("libvirt-top exits");

    let status = session
        .get_process_mut()
        .wait()
        .expect("wait for libvirt-top");
    assert!(
        matches!(status, WaitStatus::Exited(_, 0)),
        "libvirt-top exited with {status:?}"
    );
}

#[test]
fn inspect_works_when_the_connection_uri_has_userinfo() {
    let config = temp_config("inspect-userinfo");
    let binary = env!("CARGO_BIN_EXE_libvirt-top");
    let mut command = Command::new("sh");
    command.args([
        "-c",
        "read -r _; stty rows 24 cols 120; exec \"$@\"",
        "libvirt-top-test",
        binary,
        "-c",
        "test://fixture-user@/default",
        "-d",
        "100",
        "--config",
        &config,
    ]);

    let mut session = pty::spawn(command);
    session.set_expect_timeout(Some(Duration::from_secs(3)));
    let initial = session.expect("test").expect("the domain is selected");
    assert!(!String::from_utf8_lossy(initial.before()).contains("fixture-user"));

    session.send("i").expect("open domain inspection");
    let inspect = session
        .expect("<domain type=")
        .expect("the domain XML is drawn");
    assert!(!String::from_utf8_lossy(inspect.before()).contains("fixture-user"));

    session.send("\u{3}").expect("quit from the inspect popup");
    let output = session.expect(Eof).expect("libvirt-top exits");
    assert!(!String::from_utf8_lossy(output.before()).contains("fixture-user"));
    let status = session
        .get_process_mut()
        .wait()
        .expect("wait for libvirt-top");
    assert!(matches!(status, WaitStatus::Exited(_, 0)), "{status:?}");
    std::fs::remove_file(config).expect("remove the configuration fixture");
}

#[test]
fn the_tui_has_no_events_panel_before_the_first_event() {
    let config = temp_config("no-events");
    let binary = env!("CARGO_BIN_EXE_libvirt-top");

    // Tall enough for the events panel, which a short screen never shows.
    let mut command = Command::new("sh");
    command.args([
        "-c",
        &format!(
            "read -r _; stty rows 44 cols 188; exec {binary} -c test:///default -d 100 --config {config}"
        ),
    ]);

    let mut session = pty::spawn(command);
    session.set_expect_timeout(Some(Duration::from_secs(20)));

    // The screen is drawn from the top, so the events panel would come before
    // the devices table under it.
    let found = session
        .expect("disks and interfaces")
        .expect("the devices table is drawn");
    let before = String::from_utf8_lossy(found.before());
    assert!(
        !before.contains("events"),
        "no events panel before the first event: {before:?}"
    );

    session.send_line("q").expect("send the quit key");
    session.expect(Eof).expect("libvirt-top exits");
}

#[test]
fn a_forced_redraw_does_not_ask_the_terminal_anything() {
    let config = temp_config("redraw");
    let binary = env!("CARGO_BIN_EXE_libvirt-top");

    let mut command = Command::new("sh");
    command.args([
        "-c",
        &format!(
            "read -r _; stty rows 24 cols 120; exec {binary} -c test:///default -d 100 --config {config}"
        ),
    ]);

    let mut session = pty::spawn(command);
    session.set_expect_timeout(Some(Duration::from_secs(20)));
    session.expect("read-only").expect("the TUI is drawn");

    // The pty answers no queries, like a terminal that never replies to
    // one: the redraw must not wait for an answer, and draws the screen
    // whole again.
    session.send("f").expect("force a redraw");
    session.expect("VMs").expect("the screen is drawn again");

    session.send("q").expect("send the quit key");
    let output = session.expect(Eof).expect("libvirt-top exits");
    let status = session
        .get_process_mut()
        .wait()
        .expect("wait for libvirt-top");
    assert!(
        matches!(status, WaitStatus::Exited(_, 0)),
        "libvirt-top exited with {status:?}: {}",
        String::from_utf8_lossy(output.before())
    );
}

/// The TUI on the domain with a VNC and a SPICE display, after `prefix` in
/// the shell that starts it.
fn session_with_displays(name: &str, prefix: &str) -> expectrl::session::OsSession {
    let config = temp_config(name);
    let binary = env!("CARGO_BIN_EXE_libvirt-top");
    let fixture = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../tests/fixtures/displays.xml"
    );
    let mut command = Command::new("sh");
    command.args([
        "-c",
        &format!(
            "read -r _; stty rows 44 cols 188; {prefix} exec {binary} --rw -c test://{fixture} -d 100 --config {config}"
        ),
    ]);
    let mut session = pty::spawn(command);
    session.set_expect_timeout(Some(Duration::from_secs(20)));
    session.expect("desktop").expect("the domain is selected");
    session
}

#[test]
fn connecting_offers_vnc_and_spice_and_says_when_the_viewer_is_missing() {
    let mut session = session_with_displays("no-viewer", "PATH=/nonexistent");

    session.send("c").expect("connect to the domain");
    // Only the cells that changed are sent, so the text is matched by word.
    for word in ["VNC", "127.0.0.1:5900", "SPICE", "127.0.0.1:5901"] {
        session.expect(word).expect("both displays are offered");
    }
    session.send("\r").expect("pick VNC");
    session
        .expect("installed")
        .expect("the popup says that the viewer is missing");

    session.send("h").expect("close the popup");
    session.send("q").expect("send the quit key");
    session.expect(Eof).expect("libvirt-top exits");
}

#[test]
fn the_tui_comes_back_after_a_console() {
    let mut session = session_with_displays("console", "");

    session.send("c").expect("connect to the domain");
    session.expect("serial").expect("the console is offered");
    session.send("jj\r").expect("pick the console");
    // The test driver has no consoles, so virsh ends at once.
    session.expect("Cannot").expect("the popup says why");
    session.send("h").expect("close the popup");
    session.send("i").expect("the TUI takes keys again");
    session
        .expect("<domain type=")
        .expect("the domain XML is drawn");

    session.send("\u{3}").expect("quit from the inspect popup");
    session.expect(Eof).expect("libvirt-top exits");
    let status = session
        .get_process_mut()
        .wait()
        .expect("wait for libvirt-top");
    assert!(matches!(status, WaitStatus::Exited(_, 0)), "{status:?}");
}

#[test]
fn a_mouse_click_runs_a_command() {
    let mut session = session_with_displays("mouse", "");

    // The first VM is on the fifth row of the screen. A terminal sends a
    // click as the button, the column and the row.
    session
        .send("\u{1b}[<0;10;5M\u{1b}[<0;10;5m")
        .expect("click the VM");
    session
        .expect("shutdown")
        .expect("the commands popup is drawn");
    // The popup has twelve rows in the middle of 44. Its fourth is connect.
    session
        .send("\u{1b}[<0;80;20M\u{1b}[<0;80;20m")
        .expect("click the connect command");
    session.expect("SPICE").expect("the connect popup is drawn");

    session.send("\u{3}").expect("quit from the popup");
    session.expect(Eof).expect("libvirt-top exits");
}

#[test]
fn a_border_moves_with_the_mouse() {
    let mut session = session_with_displays("drag", "");

    // The list has six rows from the second one of the screen, so the charts
    // under it start on the eighth.
    // A drag is a press, moves with the button down, and a release.
    session
        .send("\u{1b}[<0;30;8M\u{1b}[<32;30;15M\u{1b}[<32;30;20M\u{1b}[<0;30;20m")
        .expect("drag the border down");
    // The titles of the charts are drawn again, on the row of the mouse.
    session
        .expect("\u{1b}[20;1H")
        .expect("the charts start on another row");

    session.send("q").expect("send the quit key");
    session.expect(Eof).expect("libvirt-top exits");
}

#[test]
fn a_mouse_click_on_a_heading_sorts_the_list() {
    let config = temp_config("heading-click");
    let binary = env!("CARGO_BIN_EXE_libvirt-top");
    let mut command = Command::new("sh");
    command.args([
        "-c",
        &format!(
            "read -r _; stty rows 44 cols 188; exec {binary} -c test:///default -d 100 --config {config}"
        ),
    ]);
    let mut session = pty::spawn(command);
    session.set_expect_timeout(Some(Duration::from_secs(20)));
    session
        .expect("disks and interfaces")
        .expect("the TUI is drawn");

    // The left button goes down on the third row, which has the headings.
    session.send("\u{1b}[<0;5;3M").expect("click HOST");
    for word in ["sort", "HOST"] {
        session.expect(word).expect("the header names the column");
    }

    session.send("q").expect("send the quit key");
    session.expect(Eof).expect("libvirt-top exits");
}
