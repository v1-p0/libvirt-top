// ABOUTME: What the guest agent of a domain says about itself.
// ABOUTME: The guest is not trusted, so every value is cleaned before it is shown.

use std::collections::{BTreeMap, HashMap};

use serde_json::Value;

/// The longest value libvirt-top shows from the guest.
const MAX_LENGTH: usize = 256;

/// A filesystem the guest reports.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Filesystem {
    /// The name of the filesystem, e.g. "sda1".
    pub name: String,
    /// Where it is mounted.
    pub mountpoint: String,
    /// What kind of filesystem it is.
    pub kind: String,
    /// How big it is, in bytes.
    pub total_bytes: Option<u64>,
    /// How much of it is used, in bytes.
    pub used_bytes: Option<u64>,
}

/// An address the guest reports.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Address {
    /// The interface it is on, by its name in the guest.
    pub interface: Option<String>,
    /// The address itself.
    pub address: String,
    /// The address family, 4 or 6.
    pub family: Option<u32>,
    /// The length of the network part.
    pub prefix: Option<u32>,
    /// What kind of address it is, e.g. "ipv4" or "dhcp".
    pub kind: String,
}

/// What the guest says about its operating system.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Os {
    /// The name of the operating system.
    pub name: String,
    /// The kernel it runs.
    pub kernel: String,
    /// The release of the kernel.
    pub release: String,
    /// The version of the operating system.
    pub version: String,
    /// The machine it runs on.
    pub machine: String,
    /// The name the guest gives itself.
    pub hostname: String,
}

/// Everything the guest agent said.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct GuestInfo {
    /// The filesystems of the guest.
    pub filesystems: Vec<Filesystem>,
    /// The addresses of the guest.
    pub addresses: Vec<Address>,
    /// The operating system of the guest.
    pub os: Os,
}

impl GuestInfo {
    /// Whether the guest said anything at all.
    pub fn is_empty(&self) -> bool {
        self.filesystems.is_empty() && self.addresses.is_empty() && self.os.name.is_empty()
    }
}

/// Read the guest information out of the parameters libvirt gave us.
///
/// The names are the ones libvirt uses: `fs.<n>.*` for the filesystems,
/// `if.<n>.name` for the name of an interface, `if.<n>.addr.<m>.*` for the
/// addresses and `os.*` for the system.
pub fn parse(parameters: &HashMap<String, String>) -> GuestInfo {
    let mut filesystems: Vec<Filesystem> = Vec::new();
    // By interface and number: each interface numbers its addresses from 0.
    let mut addresses: BTreeMap<(usize, usize), Address> = BTreeMap::new();
    let mut os = Os::default();

    // libvirt gives the parameters in no fixed order, so the interfaces are
    // read before they are matched to their addresses.
    let interfaces: Vec<String> = parameters
        .iter()
        .filter_map(|(name, value)| {
            let index = name.strip_prefix("if.")?.strip_suffix(".name")?;
            Some((index.parse::<usize>().ok()?, clean(value)))
        })
        .fold(Vec::new(), |mut interfaces, (index, name)| {
            if interfaces.len() <= index {
                interfaces.resize(index + 1, String::new());
            }
            interfaces[index] = name;
            interfaces
        });

    for (name, value) in parameters {
        let value = clean(value);
        if name == "hostname" {
            os.hostname = value;
            continue;
        }
        let Some((group, rest)) = name.split_once('.') else {
            continue;
        };

        match group {
            "fs" => {
                let Some((index, field)) = rest.split_once('.') else {
                    continue;
                };
                let Some(index) = index.parse::<usize>().ok() else {
                    continue;
                };
                while filesystems.len() <= index {
                    filesystems.push(Filesystem::default());
                }
                let filesystem = &mut filesystems[index];
                match field {
                    "name" => filesystem.name = value,
                    "mountpoint" => filesystem.mountpoint = value,
                    "fstype" => filesystem.kind = value,
                    "total-bytes" => filesystem.total_bytes = value.parse().ok(),
                    "used-bytes" => filesystem.used_bytes = value.parse().ok(),
                    _ => {}
                }
            }
            "if" => {
                // if.<n>.addr.<m>.<field>, an address on the interface at n.
                let Some((interface, rest)) = rest.split_once(".addr.") else {
                    continue;
                };
                let Some(interface) = interface.parse::<usize>().ok() else {
                    continue;
                };
                let Some((number, field)) = rest.split_once('.') else {
                    continue;
                };
                let Some(number) = number.parse::<usize>().ok() else {
                    continue;
                };
                let address = addresses.entry((interface, number)).or_default();
                address.interface = interfaces.get(interface).cloned();
                match field {
                    "addr" => address.address = value,
                    "type" => {
                        address.family = match value.as_str() {
                            "ipv4" => Some(4),
                            "ipv6" => Some(6),
                            _ => None,
                        };
                        address.kind = value;
                    }
                    "prefix" => address.prefix = value.parse().ok(),
                    _ => {}
                }
            }
            "os" => match rest {
                "name" => os.name = value,
                "kernel-release" => os.release = value,
                "kernel-version" => os.kernel = value,
                "version" => os.version = value,
                "machine" => os.machine = value,
                _ => {}
            },
            _ => {}
        }
    }

    GuestInfo {
        filesystems,
        addresses: addresses.into_values().collect(),
        os,
    }
}

/// The addresses in a reply to `guest-network-get-interfaces`.
///
/// The reply is a list of interfaces, each with its name and its addresses:
/// `{"return":[{"name":"eth0","ip-addresses":[{"ip-address":"10.0.2.15",
/// "ip-address-type":"ipv4","prefix":24}]}]}`. The loopback addresses are
/// left out, since nothing on the host can reach them.
///
/// The agent and the guest control the reply, so only what is there and has
/// the right shape is read, and every value is cleaned like the others.
pub fn parse_interfaces(reply: &Value) -> Vec<Address> {
    let mut addresses = Vec::new();
    let Some(interfaces) = reply.get("return").and_then(Value::as_array) else {
        return addresses;
    };
    for interface in interfaces {
        let name = interface
            .get("name")
            .and_then(Value::as_str)
            .map(clean)
            .unwrap_or_default();
        let Some(list) = interface.get("ip-addresses").and_then(Value::as_array) else {
            continue;
        };
        for listed in list {
            let Some(address) = listed.get("ip-address").and_then(Value::as_str) else {
                continue;
            };
            let address = clean(address);
            let kind = listed
                .get("ip-address-type")
                .and_then(Value::as_str)
                .map(clean)
                .unwrap_or_default();
            if address.is_empty() || is_loopback(&address) {
                continue;
            }
            addresses.push(Address {
                interface: (!name.is_empty()).then(|| name.clone()),
                family: match kind.as_str() {
                    "ipv4" => Some(4),
                    "ipv6" => Some(6),
                    _ => None,
                },
                prefix: listed
                    .get("prefix")
                    .and_then(Value::as_u64)
                    .and_then(|prefix| u32::try_from(prefix).ok()),
                address,
                kind,
            });
        }
    }
    addresses
}

/// The address to show for one interface of a domain.
///
/// The agent names its interfaces itself (`eth0`), while the host names the
/// device QEMU made for it (`vnet3`), so the two names never match. The
/// agent does list only the interfaces QEMU asked about, in the order of the
/// domain XML, which is the order the host lists its own: the `position`th
/// interface the host has takes the `position`th address the agent reported,
/// and the other interfaces of an interface (its IPv6 beside its IPv4) do
/// not shift it. An address the agent named after the interface is preferred
/// when the names do match.
pub fn interface_address(addresses: &[Address], name: &str, position: usize) -> Option<Address> {
    let mut named: Vec<&Address> = addresses
        .iter()
        .filter(|address| address.interface.as_deref() == Some(name))
        .collect();
    if named.is_empty() {
        let mut seen: Vec<Option<&str>> = Vec::new();
        for address in addresses {
            let interface = address.interface.as_deref();
            if !seen.contains(&interface) {
                seen.push(interface);
            }
            if seen.len() == position + 1 {
                named.push(address);
                break;
            }
        }
    }
    let all = named;
    all.iter()
        .find(|address| address.family == Some(4) && !address.address.starts_with("169.254."))
        .or_else(|| {
            all.iter()
                .find(|address| address.family == Some(6) && !is_link_local_v6(&address.address))
        })
        .or_else(|| all.first())
        .map(|address| (*address).clone())
}

/// Whether an IPv6 address is link-local, which is only reachable from its
/// own link and says less about the guest than any other address.
fn is_link_local_v6(address: &str) -> bool {
    let lower = address.to_lowercase();
    lower.starts_with("fe8")
        || lower.starts_with("fe9")
        || lower.starts_with("fea")
        || lower.starts_with("feb")
        || lower == "::"
}

/// Whether an address is the guest's own loopback, which is the same in
/// every guest and reachable from none.
fn is_loopback(address: &str) -> bool {
    address == "::1" || address.starts_with("127.")
}

/// Clean a value that came from the guest.
///
/// Control characters could mess up the screen, and so could the characters
/// that change the direction of the text or hide it. A guest could send a
/// value as long as it likes, so the length is capped too.
pub fn clean(value: &str) -> String {
    let cleaned: String = value
        .chars()
        .filter(|character| {
            (!character.is_control() || *character == '\t')
                && !matches!(
                    character,
                    '\u{200b}'..='\u{200d}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{feff}'
                )
        })
        .take(MAX_LENGTH)
        .collect();
    cleaned.trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parameters(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs
            .iter()
            .map(|(name, value)| (name.to_string(), value.to_string()))
            .collect()
    }

    #[test]
    fn the_filesystems_are_read() {
        let info = parse(&parameters(&[
            ("fs.0.name", "sda1"),
            ("fs.0.mountpoint", "/"),
            ("fs.0.fstype", "ext4"),
            ("fs.0.total-bytes", "8589934592"),
            ("fs.0.used-bytes", "4294967296"),
        ]));

        assert_eq!(info.filesystems.len(), 1);
        assert_eq!(info.filesystems[0].name, "sda1");
        assert_eq!(info.filesystems[0].mountpoint, "/");
        assert_eq!(info.filesystems[0].kind, "ext4");
        assert_eq!(info.filesystems[0].total_bytes, Some(8_589_934_592));
        assert_eq!(info.filesystems[0].used_bytes, Some(4_294_967_296));
    }

    #[test]
    fn the_addresses_are_read() {
        let info = parse(&parameters(&[
            ("if.0.name", "eth0"),
            ("if.0.addr.0.addr", "192.168.1.10"),
            ("if.0.addr.0.type", "ipv4"),
            ("if.0.addr.0.prefix", "24"),
            ("if.0.addr.1.addr", "fe80::1"),
            ("if.0.addr.1.type", "ipv6"),
        ]));

        assert_eq!(info.addresses.len(), 2);
        assert_eq!(info.addresses[0].interface.as_deref(), Some("eth0"));
        assert_eq!(info.addresses[0].address, "192.168.1.10");
        assert_eq!(info.addresses[0].family, Some(4));
        assert_eq!(info.addresses[0].prefix, Some(24));
        assert_eq!(info.addresses[0].kind, "ipv4");
        assert_eq!(info.addresses[1].address, "fe80::1");
        assert_eq!(info.addresses[1].family, Some(6));
    }

    #[test]
    fn every_interface_keeps_its_own_addresses() {
        // Each interface numbers its addresses from 0.
        let info = parse(&parameters(&[
            ("if.0.name", "lo"),
            ("if.0.addr.0.addr", "127.0.0.1"),
            ("if.0.addr.0.type", "ipv4"),
            ("if.1.name", "eth0"),
            ("if.1.addr.0.addr", "192.168.1.10"),
            ("if.1.addr.0.type", "ipv4"),
            ("if.1.addr.1.addr", "fe80::1"),
            ("if.1.addr.1.type", "ipv6"),
        ]));

        let read: Vec<(Option<&str>, &str, Option<u32>)> = info
            .addresses
            .iter()
            .map(|address| {
                (
                    address.interface.as_deref(),
                    address.address.as_str(),
                    address.family,
                )
            })
            .collect();
        assert_eq!(
            read,
            [
                (Some("lo"), "127.0.0.1", Some(4)),
                (Some("eth0"), "192.168.1.10", Some(4)),
                (Some("eth0"), "fe80::1", Some(6)),
            ]
        );
    }

    #[test]
    fn the_agent_interfaces_are_read() {
        let reply: Value = serde_json::from_str(
            r#"{"return":[
                {"name":"lo","ip-addresses":[
                    {"ip-address":"127.0.0.1","ip-address-type":"ipv4","prefix":8},
                    {"ip-address":"::1","ip-address-type":"ipv6","prefix":128}]},
                {"name":"eth0","ip-addresses":[
                    {"ip-address":"10.0.2.15","ip-address-type":"ipv4","prefix":24},
                    {"ip-address":"fe80::5054:ff:fe12:3456","ip-address-type":"ipv6","prefix":64}]},
                {"name":"eth1","ip-addresses":[]}]}"#,
        )
        .expect("the reply is JSON");

        let addresses = parse_interfaces(&reply);

        // The loopback is the guest's own, and eth1 has no address.
        assert_eq!(addresses.len(), 2);
        assert_eq!(addresses[0].interface.as_deref(), Some("eth0"));
        assert_eq!(addresses[0].address, "10.0.2.15");
        assert_eq!(addresses[0].family, Some(4));
        assert_eq!(addresses[0].prefix, Some(24));
        assert_eq!(addresses[0].kind, "ipv4");
        assert_eq!(addresses[1].address, "fe80::5054:ff:fe12:3456");
        assert_eq!(addresses[1].family, Some(6));
    }

    fn reported(interface: &str, address: &str, family: u32) -> Address {
        Address {
            interface: Some(interface.to_string()),
            address: address.to_string(),
            family: Some(family),
            prefix: None,
            kind: format!("ipv{family}"),
        }
    }

    #[test]
    fn an_interface_takes_the_addresses_the_agent_gave_for_it() {
        let addresses = vec![
            reported("lo", "10.0.2.15", 4),
            reported("eth0", "10.0.2.16", 4),
        ];

        // The agent names its own interfaces, not the host's devices, so
        // `eth0` takes what the agent said on `eth0`, not the first address
        // of its list.
        let found = interface_address(&addresses, "eth0", 0);
        assert_eq!(
            found.map(|address| address.address),
            Some("10.0.2.16".to_string())
        );
    }

    #[test]
    fn a_host_name_finds_the_address_of_its_interface_by_position() {
        // The names never match (`vnet2` against `eth1`), and eth0 has two
        // addresses, so the position of the interface on the host is what
        // finds its address, not the position of an address in the list.
        let addresses = vec![
            reported("eth0", "10.0.2.15", 4),
            reported("eth0", "fe80::1", 6),
            reported("eth1", "10.0.3.15", 4),
        ];

        let found = interface_address(&addresses, "vnet2", 1);
        assert_eq!(
            found.map(|address| address.address),
            Some("10.0.3.15".to_string())
        );
        assert_eq!(interface_address(&addresses, "vnet3", 2), None);
    }

    #[test]
    fn a_routable_address_is_preferred_over_the_link_local_ones() {
        let addresses = vec![
            reported("eth0", "fe80::5054:ff:fe12:3456", 6),
            reported("eth0", "169.254.10.1", 4),
            reported("eth0", "10.0.2.15", 4),
            reported("eth0", "fd00::15", 6),
        ];

        let found = interface_address(&addresses, "eth0", 0);
        assert_eq!(
            found.map(|address| address.address),
            Some("10.0.2.15".to_string())
        );

        // A guest on IPv6 only still gets the address that reaches it.
        let addresses = vec![
            reported("eth0", "fe80::1", 6),
            reported("eth0", "fd00::15", 6),
        ];
        let found = interface_address(&addresses, "eth0", 0);
        assert_eq!(
            found.map(|address| address.address),
            Some("fd00::15".to_string())
        );

        // With nothing but link-local addresses, one of them is shown.
        let addresses = vec![reported("eth0", "fe80::1", 6)];
        let found = interface_address(&addresses, "eth0", 0);
        assert_eq!(
            found.map(|address| address.address),
            Some("fe80::1".to_string())
        );
    }

    #[test]
    fn an_agent_reply_of_another_shape_reads_as_no_addresses() {
        for reply in [
            serde_json::json!({}),
            serde_json::json!({"return": "eth0"}),
            serde_json::json!({"return": [{"name": "eth0"}]}),
            serde_json::json!({"return": [{"ip-addresses": [{"prefix": 24}]}]}),
        ] {
            assert!(
                parse_interfaces(&reply).is_empty(),
                "{reply} has no addresses"
            );
        }
    }

    #[test]
    fn the_agent_cannot_push_the_screen_around_with_an_address() {
        let reply = serde_json::json!({"return": [{"name": "eth0", "ip-addresses": [
            {"ip-address": "10.0.2.15\u{1b}[31m", "ip-address-type": "ipv4", "prefix": 24}
        ]}]});

        let addresses = parse_interfaces(&reply);

        assert_eq!(addresses[0].address, "10.0.2.15[31m");
    }

    #[test]
    fn the_operating_system_is_read() {
        let info = parse(&parameters(&[
            ("os.name", "Debian GNU/Linux"),
            ("os.kernel-release", "6.1.0-18-amd64"),
            ("os.kernel-version", "6.1.0"),
            ("os.version", "12 (bookworm)"),
            ("os.machine", "x86_64"),
            ("hostname", "web-01"),
        ]));

        assert_eq!(info.os.name, "Debian GNU/Linux");
        assert_eq!(info.os.release, "6.1.0-18-amd64");
        assert_eq!(info.os.kernel, "6.1.0");
        assert_eq!(info.os.machine, "x86_64");
        assert_eq!(info.os.hostname, "web-01");
    }

    #[test]
    fn control_characters_are_stripped() {
        let cleaned = clean("bad\u{1b}[31mname\n");

        assert_eq!(cleaned, "bad[31mname");
    }

    #[test]
    fn the_characters_that_hide_text_are_stripped() {
        // A right-to-left override and a zero-width space.
        let cleaned = clean("a\u{202e}b\u{200b}c");

        assert_eq!(cleaned, "abc");
    }

    #[test]
    fn a_very_long_value_is_cut() {
        let cleaned = clean(&"x".repeat(1000));

        assert_eq!(cleaned.len(), MAX_LENGTH);
    }

    #[test]
    fn nothing_from_the_guest_is_empty() {
        let info = parse(&parameters(&[]));

        assert!(info.is_empty());
    }
}
