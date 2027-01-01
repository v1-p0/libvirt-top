// ABOUTME: Connects to a guest: its VNC or SPICE screen, or its serial console.
// ABOUTME: A screen opens in remote-viewer, over an SSH tunnel for a remote host.

use std::io::{BufRead, BufReader};
use std::net::TcpListener;
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, Sender};
use std::thread;

use crate::domain_xml;
use crate::uri;

/// The program that shows a VNC or a SPICE display.
const VIEWER: &str = "remote-viewer";

/// The line the remote end of a tunnel prints when the tunnel is up.
const TUNNEL_READY: &str = "libvirt-top-tunnel-ready";

/// The protocol of a display.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Protocol {
    Vnc,
    Spice,
}

impl Protocol {
    /// The name shown to the user.
    fn name(self) -> &'static str {
        match self {
            Self::Vnc => "VNC",
            Self::Spice => "SPICE",
        }
    }

    /// The scheme of its addresses.
    fn scheme(self) -> &'static str {
        match self {
            Self::Vnc => "vnc",
            Self::Spice => "spice",
        }
    }
}

/// A display of a running domain, as its host sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Display {
    /// The protocol it speaks.
    pub protocol: Protocol,
    /// The address it listens on.
    pub address: String,
    /// The port it listens on.
    pub port: u16,
}

/// One way to connect to a domain.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    /// Its screen, in a window of its own.
    Display(Display),
    /// Its serial console, in the terminal of libvirt-top.
    Console,
}

impl Target {
    /// The text shown in the connect popup.
    pub fn label(&self) -> String {
        match self {
            Self::Display(display) => format!(
                "{:<6} {}:{}",
                display.protocol.name(),
                bracketed(&display.address),
                display.port
            ),
            Self::Console => "serial console".to_string(),
        }
    }
}

/// A target the user picked, with the domain it belongs to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Connection {
    /// The host the domain is on.
    pub host: String,
    /// The domain to connect to.
    pub domain: String,
    /// The way to connect to it.
    pub target: Target,
}

/// The ways to connect to a running domain, from its XML.
///
/// A display without a TCP port, such as one on a socket, is left out.
pub fn targets(xml: &str) -> Vec<Target> {
    let displays = domain_xml::graphics(xml)
        .into_iter()
        .filter_map(|graphics| {
            let protocol = match graphics.kind.as_str() {
                "vnc" => Protocol::Vnc,
                "spice" => Protocol::Spice,
                _ => return None,
            };
            let address = graphics.address.unwrap_or_else(|| "127.0.0.1".to_string());
            is_host(&address).then_some(Target::Display(Display {
                protocol,
                address,
                port: graphics.port?,
            }))
        });
    displays
        .chain(domain_xml::has_console(xml).then_some(Target::Console))
        .collect()
}

/// Whether a text is a host name or an address, and nothing a command could
/// take for an option.
fn is_host(text: &str) -> bool {
    !text.is_empty()
        && !text.starts_with('-')
        && text
            .chars()
            .all(|one| one.is_ascii_alphanumeric() || matches!(one, '.' | '-' | '_' | ':' | '%'))
}

/// An address the way it goes before a port: IPv6 needs brackets.
fn bracketed(address: &str) -> String {
    if address.contains(':') {
        format!("[{address}]")
    } else {
        address.to_string()
    }
}

/// The address remote-viewer opens.
fn address(protocol: Protocol, address: &str, port: u16) -> String {
    format!("{}://{}:{port}", protocol.scheme(), bracketed(address))
}

/// How to reach a display from this machine.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Route {
    /// The address, seen from the end of the tunnel when there is one.
    address: String,
    /// The port on that address.
    port: u16,
    /// The tunnel to reach it through.
    tunnel: Option<Tunnel>,
}

/// The SSH connection a display is reached through.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Tunnel {
    host: String,
    user: Option<String>,
    port: Option<String>,
    keyfile: Option<String>,
}

impl Tunnel {
    /// The tunnel of the authority and the query of an SSH connection URI.
    fn new(authority: &str, rest: &str) -> Result<Self, String> {
        let host = uri::host(authority);
        let credentials = authority.rsplit_once('@').map(|(user, _)| user);
        let after_user = authority
            .rsplit_once('@')
            .map_or(authority, |(_, after)| after);
        let port = after_user
            .strip_prefix(host)
            .and_then(|port| port.strip_prefix(':'));
        let query = rest.split_once('?').map_or("", |(_, query)| query);

        let host = host.trim_start_matches('[').trim_end_matches(']');
        if !is_host(host) {
            return Err("the connection has a host name that ssh cannot use".to_string());
        }
        Ok(Self {
            host: host.to_string(),
            // The password of a URI is not for the arguments of a process.
            user: credentials
                .map(|user| user.split(':').next().unwrap_or(user).to_string())
                .filter(|user| !user.is_empty()),
            port: port.map(str::to_string),
            keyfile: query
                .split('&')
                .find_map(|option| option.strip_prefix("keyfile="))
                .map(str::to_string),
        })
    }

    /// The arguments of `ssh` that bring a remote port to a local one.
    ///
    /// The remote command says when the tunnel is up. It ends when libvirt-top
    /// closes its input, and ssh then stays for as long as a viewer uses the
    /// tunnel. BatchMode keeps ssh from asking for a password over the TUI.
    fn arguments(&self, local_port: u16, address: &str, port: u16) -> Vec<String> {
        let mut arguments: Vec<String> = [
            "-T",
            "-o",
            "BatchMode=yes",
            "-o",
            "ExitOnForwardFailure=yes",
            "-o",
            "ConnectTimeout=10",
            "-L",
        ]
        .map(str::to_string)
        .to_vec();
        arguments.push(format!(
            "127.0.0.1:{local_port}:{}:{port}",
            bracketed(address)
        ));
        for (flag, value) in [
            ("-l", &self.user),
            ("-p", &self.port),
            ("-i", &self.keyfile),
        ] {
            if let Some(value) = value {
                arguments.extend([flag.to_string(), value.clone()]);
            }
        }
        arguments.extend([
            "--".to_string(),
            self.host.clone(),
            format!("echo {TUNNEL_READY}; exec cat"),
        ]);
        arguments
    }

    /// Open the tunnel and wait until it is up.
    fn open(&self, local_port: u16, address: &str, port: u16) -> Result<Child, String> {
        let mut child = Command::new("ssh")
            .args(self.arguments(local_port, address, port))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .process_group(0)
            .spawn()
            .map_err(|error| not_started("ssh", &error))?;

        let ready = child.stdout.take().is_some_and(|output| {
            BufReader::new(output)
                .lines()
                .map_while(Result::ok)
                .any(|line| line.trim() == TUNNEL_READY)
        });
        if ready {
            return Ok(child);
        }
        let output = child
            .wait_with_output()
            .map_err(|error| error.to_string())?;
        Err(format!(
            "no SSH tunnel to {}: {}",
            self.host,
            reason(&output.stderr, &output.status)
        ))
    }
}

/// How to reach a display of a domain on the connection `uri`.
fn route(uri: &str, display: &Display) -> Result<Route, String> {
    // A display on every interface is reached on the loopback of its host.
    let (address, everywhere) = match display.address.as_str() {
        "0.0.0.0" => ("127.0.0.1", true),
        "::" => ("::1", true),
        other => (other, false),
    };
    let direct = |address: &str| Route {
        address: address.to_string(),
        port: display.port,
        tunnel: None,
    };

    let Some((scheme, authority, rest)) = uri::split_authority(uri) else {
        return Ok(direct(address));
    };
    let host = uri::host(authority);
    if host.is_empty() {
        return Ok(direct(address));
    }
    let transport = scheme.split_once('+').map(|(_, transport)| transport);
    if matches!(transport, Some("ssh" | "libssh" | "libssh2")) {
        return Ok(Route {
            tunnel: Some(Tunnel::new(authority, rest)?),
            ..direct(address)
        });
    }
    if everywhere {
        return Ok(direct(host.trim_start_matches('[').trim_end_matches(']')));
    }
    if !uri::is_local(uri)
        && (address == "localhost" || address == "::1" || address.starts_with("127."))
    {
        return Err(
            "the display only listens on the host itself: use a qemu+ssh:// connection".to_string(),
        );
    }
    Ok(direct(address))
}

/// The command that opens the serial console of a domain.
pub fn console_command(uri: &str, domain: &str) -> Command {
    let mut command = Command::new("virsh");
    command.args(["-c", uri, "console"]);
    // One argument, so a name that starts with a dash is not an option.
    command.arg(format!("--domain={domain}"));
    command
}

/// Run the serial console of a domain in this terminal until the user
/// leaves it.
///
/// The terminal must be out of the mode of the TUI.
pub fn run_console(uri: &str, domain: &str) -> Result<(), String> {
    let output = console_command(uri, domain)
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| not_started("virsh", &error))?
        .wait_with_output()
        .map_err(|error| error.to_string())?;
    if output.status.success() {
        return Ok(());
    }
    Err(format!(
        "no console: {}",
        reason(&output.stderr, &output.status)
    ))
}

/// A viewer that did not work.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    /// The host the domain is on.
    pub host: String,
    /// The domain the viewer was for.
    pub domain: String,
    /// What went wrong.
    pub reason: String,
}

/// Starts the viewers and hears which of them failed.
pub struct Viewers {
    sender: Sender<Failure>,
    receiver: Receiver<Failure>,
}

impl Default for Viewers {
    fn default() -> Self {
        let (sender, receiver) = std::sync::mpsc::channel();
        Self { sender, receiver }
    }
}

impl Viewers {
    /// Open a display in a window of its own, without waiting for it.
    pub fn open(&self, uri: &str, host: String, domain: String, display: Display) {
        let sender = self.sender.clone();
        let uri = uri.to_string();
        thread::spawn(move || {
            if let Err(reason) = run_viewer(&uri, &domain, &display) {
                let _ = sender.send(Failure {
                    host,
                    domain,
                    reason,
                });
            }
        });
    }

    /// Take a failure if one is waiting.
    pub fn try_recv(&self) -> Option<Failure> {
        self.receiver.try_recv().ok()
    }
}

/// Run the viewer of a display until its window is closed.
fn run_viewer(uri: &str, domain: &str, display: &Display) -> Result<(), String> {
    let route = route(uri, display)?;
    let mut tunnel = None;
    let target = match &route.tunnel {
        Some(ssh) => {
            let port = free_port().map_err(|error| format!("no free local port: {error}"))?;
            tunnel = Some(ssh.open(port, &route.address, route.port)?);
            address(display.protocol, "127.0.0.1", port)
        }
        None => address(display.protocol, &route.address, route.port),
    };

    // The viewer outlives libvirt-top: it has a process group of its own, and no
    // pipe that breaks when libvirt-top is gone.
    let status = Command::new(VIEWER)
        .arg(format!("--title={domain}"))
        .arg("--")
        .arg(&target)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .status();

    if let Some(mut tunnel) = tunnel {
        let _ = tunnel.kill();
        let _ = tunnel.wait();
    }
    match status {
        Ok(status) if status.success() => Ok(()),
        Ok(status) => Err(format!("{VIEWER} {target}: {status}")),
        Err(error) => Err(not_started(VIEWER, &error)),
    }
}

/// A local port nothing listens on.
fn free_port() -> std::io::Result<u16> {
    Ok(TcpListener::bind(("127.0.0.1", 0))?.local_addr()?.port())
}

/// Why a program did not start.
fn not_started(program: &str, error: &std::io::Error) -> String {
    if error.kind() == std::io::ErrorKind::NotFound {
        format!("{program} is not installed")
    } else {
        format!("{program}: {error}")
    }
}

/// The last thing a program said before it failed, or how it ended.
fn reason(stderr: &[u8], status: &std::process::ExitStatus) -> String {
    String::from_utf8_lossy(stderr)
        .lines()
        .map(str::trim)
        .rfind(|line| !line.is_empty())
        .map_or_else(|| status.to_string(), str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A display on an address, with a port of its own.
    fn display(address: &str) -> Display {
        Display {
            protocol: Protocol::Vnc,
            address: address.to_string(),
            port: 5900,
        }
    }

    #[test]
    fn a_vm_offers_its_displays_and_its_console() {
        let xml = r#"<domain><devices>
          <console type='pty'><target port='0'/></console>
          <graphics type='sdl' display=':0'/>
          <graphics type='vnc' port='5900' listen='127.0.0.1'/>
          <graphics type='spice' port='5901' listen='127.0.0.1'/>
        </devices></domain>"#;

        let labels: Vec<String> = targets(xml).iter().map(Target::label).collect();

        assert_eq!(
            labels,
            [
                "VNC    127.0.0.1:5900",
                "SPICE  127.0.0.1:5901",
                "serial console"
            ]
        );
    }

    #[test]
    fn a_container_offers_its_console() {
        let xml = "<domain type='lxc'><devices><console type='pty'><target type='lxc'/></console></devices></domain>";

        assert_eq!(targets(xml), [Target::Console]);
    }

    #[test]
    fn a_display_that_cannot_be_reached_is_left_out() {
        let xml = r#"<domain><devices>
          <graphics type='vnc' port='-1' autoport='yes'/>
          <graphics type='spice' port='5901' listen='-oProxyCommand=x'/>
        </devices></domain>"#;

        assert!(targets(xml).is_empty());
    }

    #[test]
    fn a_local_display_is_opened_directly() {
        let route = route("qemu:///system", &display("127.0.0.1")).expect("a route");
        assert_eq!(route.tunnel, None);
        assert_eq!(
            address(Protocol::Vnc, &route.address, route.port),
            "vnc://127.0.0.1:5900"
        );

        // An address that means every interface is not one to connect to.
        for (any, local) in [("0.0.0.0", "127.0.0.1"), ("::", "::1")] {
            let route = super::route("qemu:///system", &display(any)).expect("a route");
            assert_eq!(route.address, local);
        }
    }

    #[test]
    fn an_ipv6_address_gets_brackets() {
        assert_eq!(address(Protocol::Spice, "::1", 5901), "spice://[::1]:5901");
    }

    #[test]
    fn a_host_over_ssh_gets_a_tunnel() {
        let route = route(
            "qemu+ssh://root@server:2222/system?keyfile=/keys/id&no_tty=1",
            &display("127.0.0.1"),
        )
        .expect("a route");

        let tunnel = route.tunnel.expect("a tunnel");
        assert_eq!(
            tunnel,
            Tunnel {
                host: "server".to_string(),
                user: Some("root".to_string()),
                port: Some("2222".to_string()),
                keyfile: Some("/keys/id".to_string()),
            }
        );
        let arguments = tunnel.arguments(40000, "::1", 5900).join(" ");
        assert!(
            arguments
                .contains("-L 127.0.0.1:40000:[::1]:5900 -l root -p 2222 -i /keys/id -- server "),
            "{arguments}"
        );
        assert!(arguments.contains("BatchMode=yes"), "{arguments}");
    }

    #[test]
    fn a_password_in_the_uri_does_not_reach_the_ssh_arguments() {
        let uri = format!("qemu+ssh://{}:{}@server/system", "user", "secret");

        let tunnel = route(&uri, &display("127.0.0.1"))
            .expect("a route")
            .tunnel
            .expect("a tunnel");

        assert_eq!(tunnel.user.as_deref(), Some("user"));
    }

    #[test]
    fn a_host_that_looks_like_an_option_is_refused() {
        assert!(route("qemu+ssh://-oProxyCommand=x/system", &display("127.0.0.1")).is_err());
    }

    #[test]
    fn a_host_without_ssh_is_reached_on_its_own_address() {
        let everywhere = route("qemu+tls://server/system", &display("0.0.0.0")).expect("a route");
        assert_eq!(everywhere.address, "server");
        assert_eq!(everywhere.tunnel, None);

        let one = route("qemu+tls://server/system", &display("192.0.2.7")).expect("a route");
        assert_eq!(one.address, "192.0.2.7");

        let error = route("qemu+tls://server/system", &display("127.0.0.1")).unwrap_err();
        assert!(error.contains("only listens on the host itself"), "{error}");
    }

    #[test]
    fn the_console_command_keeps_the_name_in_one_argument() {
        let command = console_command("lxc:///system", "-a name");

        let arguments: Vec<_> = command.get_args().collect();
        assert_eq!(command.get_program(), "virsh");
        assert_eq!(
            arguments,
            ["-c", "lxc:///system", "console", "--domain=-a name"]
        );
    }
}
