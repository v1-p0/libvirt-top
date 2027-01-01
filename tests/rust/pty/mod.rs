// ABOUTME: Starts a command of a test in a pseudo terminal that has the size that the test sets.
// ABOUTME: The command is a shell script that starts with `read -r _; stty rows ROWS cols COLS;`.

use std::process::Command;

use expectrl::session::OsSession;
use expectrl::{Expect, Session};

/// Starts the script and sends the line that its `read` waits for.
///
/// `Session::spawn` sets the terminal to 80x24 after the child starts. Without
/// the wait, this can occur after the `stty` of the script and undo its size.
pub fn spawn(command: Command) -> OsSession {
    let mut session = Session::spawn(command).expect("spawn libvirt-top in a pty");
    session.send_line("").expect("let the script set the size");
    session
}
