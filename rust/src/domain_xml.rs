// ABOUTME: A small scanner for the parts of the domain XML that libvirt-top shows.
// ABOUTME: It finds the interfaces, the disks and the displays, and tells the operating system.

use crate::sample::OsFamily;

/// One interface of a domain, from its XML.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Interface {
    /// The MAC address of the interface.
    pub mac: Option<String>,
    /// The network it is attached to.
    pub network: Option<String>,
    /// The device name inside the guest.
    pub target: Option<String>,
}

/// One disk of a domain, from its XML.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Disk {
    /// The device name inside the guest.
    pub target: Option<String>,
    /// The file the disk lives in.
    pub source: Option<String>,
}

/// One display of a domain, from its XML.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Graphics {
    /// The protocol, such as `vnc` or `spice`.
    pub kind: String,
    /// The TCP port without TLS, while the domain runs and has one.
    pub port: Option<u16>,
    /// The address the display listens on.
    pub address: Option<String>,
}

/// The interfaces of a domain, in the order the XML lists them.
pub fn interfaces(xml: &str) -> Vec<Interface> {
    blocks(xml, "interface")
        .into_iter()
        .map(|block| Interface {
            mac: attribute(block, "mac", "address"),
            network: attribute(block, "source", "network"),
            target: attribute(block, "target", "dev"),
        })
        .collect()
}

/// The disks of a domain, in the order the XML lists them.
pub fn disks(xml: &str) -> Vec<Disk> {
    blocks(xml, "disk")
        .into_iter()
        .map(|block| Disk {
            target: attribute(block, "target", "dev"),
            source: attribute(block, "source", "file"),
        })
        .collect()
}

/// The displays of a domain, in the order the XML lists them.
pub fn graphics(xml: &str) -> Vec<Graphics> {
    blocks(xml, "graphics")
        .into_iter()
        .map(|block| Graphics {
            kind: attribute(block, "graphics", "type").unwrap_or_default(),
            // libvirt writes port -1 while it has not picked one.
            port: attribute(block, "graphics", "port").and_then(|port| port.parse().ok()),
            address: attribute(block, "listen", "address")
                .or_else(|| attribute(block, "graphics", "listen")),
        })
        .collect()
}

/// Whether a domain has a console.
pub fn has_console(xml: &str) -> bool {
    !blocks(xml, "console").is_empty()
}

/// Whether the QEMU guest agent channel of a domain is connected.
///
/// Libvirt writes `state='connected'` on the channel target while the agent
/// is connected, and `state='disconnected'` while it is not. A domain without
/// the channel, or one whose XML does not say, gives `None`.
pub fn guest_agent(xml: &str) -> Option<bool> {
    for channel in blocks(xml, "channel") {
        if attribute(channel, "target", "name").as_deref() != Some("org.qemu.guest_agent.0") {
            continue;
        }
        return match attribute(channel, "target", "state").as_deref() {
            Some("connected") => Some(true),
            Some("disconnected") => Some(false),
            _ => None,
        };
    }
    None
}

/// The words in a domain name that tell it runs Linux.
const LINUX_NAMES: [&str; 23] = [
    "alma",
    "almalinux",
    "alpine",
    "arch",
    "archlinux",
    "cachyos",
    "centos",
    "debian",
    "endeavouros",
    "fedora",
    "gentoo",
    "kali",
    "linux",
    "manjaro",
    "mint",
    "nixos",
    "opensuse",
    "proxmox",
    "rhel",
    "rocky",
    "suse",
    "talos",
    "ubuntu",
];

/// The operating system of a domain, from its XML and its name.
///
/// The tools that create a VM write what it runs in the libosinfo metadata.
/// Without that, the Apple SMC is a device only macOS needs and the Hyper-V
/// features are there for Windows. The name is the last thing to go by. A
/// system without an icon, or one nothing tells about, gives `None`.
pub fn os_family(xml: &str, name: &str) -> Option<OsFamily> {
    if let Some(id) = attribute(xml, "libosinfo:os", "id") {
        return family_of_id(&id);
    }
    if xml.contains("isa-applesmc") {
        return Some(OsFamily::Macos);
    }
    if !blocks(xml, "hyperv").is_empty() {
        return Some(OsFamily::Windows);
    }
    family_of_name(name)
}

/// The operating system behind a libosinfo id, such as
/// `http://microsoft.com/win/11`.
fn family_of_id(id: &str) -> Option<OsFamily> {
    let id = id.to_lowercase();
    if id.contains("//microsoft.com/") {
        Some(OsFamily::Windows)
    } else if id.contains("//apple.com/") {
        Some(OsFamily::Macos)
    } else if [
        "bsd",
        "solaris",
        "illumos",
        "haiku",
        "novell.com",
        "unknown",
    ]
    .iter()
    .any(|other| id.contains(other))
    {
        None
    } else {
        Some(OsFamily::Linux)
    }
}

/// The operating system a domain name tells, by its words without the version
/// at their end: `win11` and `ubuntu24-web` do, `twin` and `search` do not.
fn family_of_name(name: &str) -> Option<OsFamily> {
    let name = name.to_lowercase();
    name.split(|c: char| !c.is_ascii_alphanumeric())
        .map(|word| word.trim_end_matches(|c: char| c.is_ascii_digit()))
        .find_map(|word| match word {
            "win" | "windows" => Some(OsFamily::Windows),
            "macos" | "osx" | "hackintosh" => Some(OsFamily::Macos),
            word if LINUX_NAMES.contains(&word) => Some(OsFamily::Linux),
            _ => None,
        })
}

/// The elements with that name, as the text between the tags.
fn blocks<'a>(xml: &'a str, name: &str) -> Vec<&'a str> {
    let open = format!("<{name}");
    let close = format!("</{name}>");
    let mut out = Vec::new();
    let mut rest = xml;

    while let Some(start) = rest.find(&open) {
        let after = &rest[start + open.len()..];
        if !after.starts_with([' ', '\t', '\n', '\r', '>', '/']) {
            rest = after;
            continue;
        }
        // An element without content ends at its own tag.
        if let Some(end) = after.find('>')
            && after[..end].ends_with('/')
        {
            let end = start + open.len() + end + 1;
            out.push(&rest[start..end]);
            rest = &rest[end..];
            continue;
        }
        let Some(end) = rest[start..].find(&close) else {
            break;
        };
        out.push(&rest[start..start + end]);
        rest = &rest[start + end + close.len()..];
    }

    out
}

/// The value of an attribute of an element, in either quote style.
fn attribute(block: &str, element: &str, name: &str) -> Option<String> {
    let start = block.find(&format!("<{element} "))?;
    let rest = &block[start..];
    let rest = &rest[..rest.find('>').unwrap_or(rest.len())];

    for quote in ['\'', '"'] {
        // The space keeps `port` from matching `autoport`.
        let key = format!(" {name}={quote}");
        let Some(value_start) = rest.find(&key) else {
            continue;
        };
        let rest = &rest[value_start + key.len()..];
        let Some(end) = rest.find(quote) else {
            continue;
        };
        return Some(rest[..end].to_string());
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const XML: &str = r#"<domain type='kvm'>
  <devices>
    <disk type='file' device='disk'>
      <source file='/var/lib/libvirt/images/web.img'/>
      <target dev='vda' bus='virtio'/>
    </disk>
    <disk type='block' device='disk'>
      <source file='/dev/sdb'/>
      <target dev='vdb' bus='virtio'/>
    </disk>
    <interface type='network'>
      <mac address='52:54:00:11:22:33'/>
      <source network='default'/>
      <target dev='vnet0'/>
    </interface>
    <interface type='bridge'>
      <mac address='52:54:00:44:55:66'/>
      <source bridge='br0'/>
      <target dev='vnet1'/>
    </interface>
  </devices>
</domain>"#;

    #[test]
    fn the_interfaces_are_found_in_order() {
        let interfaces = interfaces(XML);

        assert_eq!(interfaces.len(), 2);
        assert_eq!(interfaces[0].mac.as_deref(), Some("52:54:00:11:22:33"));
        assert_eq!(interfaces[0].network.as_deref(), Some("default"));
        assert_eq!(interfaces[0].target.as_deref(), Some("vnet0"));
        assert_eq!(interfaces[1].mac.as_deref(), Some("52:54:00:44:55:66"));
        assert_eq!(interfaces[1].network.as_deref(), None);
        assert_eq!(interfaces[1].target.as_deref(), Some("vnet1"));
    }

    #[test]
    fn the_disks_are_found_in_order() {
        let disks = disks(XML);

        assert_eq!(disks.len(), 2);
        assert_eq!(disks[0].target.as_deref(), Some("vda"));
        assert_eq!(
            disks[0].source.as_deref(),
            Some("/var/lib/libvirt/images/web.img")
        );
        assert_eq!(disks[1].target.as_deref(), Some("vdb"));
    }

    #[test]
    fn an_element_without_the_attribute_is_none() {
        let interfaces = interfaces(XML);

        assert_eq!(interfaces[1].network, None);
    }

    #[test]
    fn the_guest_agent_channel_says_when_it_is_connected() {
        let xml = r#"<domain><devices>
          <channel type='unix'>
            <target type='virtio' name='org.qemu.guest_agent.0' state='connected'/>
          </channel>
        </devices></domain>"#;

        assert_eq!(guest_agent(xml), Some(true));
    }

    #[test]
    fn the_guest_agent_channel_can_be_disconnected_or_unstated() {
        let disconnected = r#"<domain><devices><channel type='unix'>
          <target type='virtio' name='org.qemu.guest_agent.0' state='disconnected'/>
        </channel></devices></domain>"#;
        let unstated = r#"<domain><devices><channel type='unix'>
          <target type='virtio' name='org.qemu.guest_agent.0'/>
        </channel></devices></domain>"#;

        assert_eq!(guest_agent(disconnected), Some(false));
        assert_eq!(guest_agent(unstated), None);
    }

    #[test]
    fn another_channel_is_not_the_guest_agent() {
        let xml = r#"<domain><devices><channel type='unix'>
          <target type='virtio' name='org.qemu.guest_agent.1' state='connected'/>
        </channel></devices></domain>"#;

        assert_eq!(guest_agent(xml), None);
        assert_eq!(guest_agent("<domain><devices/></domain>"), None);
    }

    #[test]
    fn the_agent_attributes_work_in_any_order() {
        let xml = r#"<domain><devices><channel type='unix'>
          <target state="connected" type='virtio' name="org.qemu.guest_agent.0"/>
        </channel></devices></domain>"#;

        assert_eq!(guest_agent(xml), Some(true));
    }

    #[test]
    fn double_quotes_work_too() {
        let xml = r#"<domain><devices><interface type='network'><mac address="52:54:00:00:00:01"/></interface></devices></domain>"#;

        let interfaces = interfaces(xml);

        assert_eq!(interfaces[0].mac.as_deref(), Some("52:54:00:00:00:01"));
    }

    #[test]
    fn xml_without_interfaces_gives_nothing() {
        assert!(interfaces("<domain><devices/></domain>").is_empty());
        assert!(disks("<domain><devices/></domain>").is_empty());
    }

    #[test]
    fn an_element_with_the_same_prefix_is_not_matched() {
        let xml = "<domain><devices><diskmodel/></devices></domain>";

        assert!(disks(xml).is_empty());
    }

    #[test]
    fn the_displays_are_found_in_order() {
        let xml = r#"<domain><devices>
          <graphics type='sdl' display=':0'/>
          <graphics type='vnc' port='5900' autoport='yes' listen='127.0.0.1'>
            <listen type='address' address='127.0.0.1'/>
          </graphics>
          <graphics type='spice' port='5901' tlsPort='5902' autoport='yes' listen='::1'>
            <listen type='address' address='::1'/>
            <image compression='off'/>
          </graphics>
        </devices></domain>"#;

        let graphics = graphics(xml);

        assert_eq!(graphics.len(), 3);
        assert_eq!(graphics[0].kind, "sdl");
        assert_eq!(graphics[0].port, None);
        assert_eq!(graphics[1].kind, "vnc");
        assert_eq!(graphics[1].port, Some(5900));
        assert_eq!(graphics[1].address.as_deref(), Some("127.0.0.1"));
        assert_eq!(graphics[2].kind, "spice");
        assert_eq!(graphics[2].port, Some(5901));
        assert_eq!(graphics[2].address.as_deref(), Some("::1"));
    }

    #[test]
    fn a_display_without_a_port_has_none() {
        // A stopped VM, a socket and a display with only a TLS port.
        let xml = r#"<domain><devices>
          <graphics type='vnc' port='-1' autoport='yes'/>
          <graphics type='vnc' socket='/run/vnc.sock'>
            <listen type='socket' socket='/run/vnc.sock'/>
          </graphics>
          <graphics type='spice' tlsPort='5902' autoport='no'/>
        </devices></domain>"#;

        let ports: Vec<_> = graphics(xml).iter().map(|one| one.port).collect();

        assert_eq!(ports, [None, None, None]);
    }

    /// The XML of a domain with that libosinfo id.
    fn with_os_id(id: &str) -> String {
        format!(
            r#"<domain><metadata><libosinfo:libosinfo xmlns:libosinfo="http://libosinfo.org/xmlns/libvirt/domain/1.0">
              <libosinfo:os id="{id}"/>
            </libosinfo:libosinfo></metadata></domain>"#
        )
    }

    #[test]
    fn the_metadata_tells_the_operating_system() {
        for (id, family) in [
            ("http://microsoft.com/win/11", Some(OsFamily::Windows)),
            ("http://apple.com/macosx/10.7", Some(OsFamily::Macos)),
            (
                "http://archlinux.org/archlinux/rolling",
                Some(OsFamily::Linux),
            ),
            ("http://ubuntu.com/ubuntu/24.04", Some(OsFamily::Linux)),
            ("http://freebsd.org/freebsd/14.0", None),
        ] {
            // The metadata goes before a name that says something else.
            assert_eq!(os_family(&with_os_id(id), "debian"), family, "{id}");
        }
    }

    #[test]
    fn the_devices_tell_the_operating_system() {
        let macos = "<domain><qemu:commandline><qemu:arg value='isa-applesmc,osk=x'/></qemu:commandline></domain>";
        let windows = "<domain><features><hyperv mode='custom'><relaxed state='on'/></hyperv></features></domain>";

        assert_eq!(os_family(macos, "vm"), Some(OsFamily::Macos));
        assert_eq!(os_family(windows, "vm"), Some(OsFamily::Windows));
    }

    #[test]
    fn the_name_tells_the_operating_system_when_nothing_else_does() {
        for (name, family) in [
            ("cachyos", Some(OsFamily::Linux)),
            ("ubuntu24-web", Some(OsFamily::Linux)),
            ("win11", Some(OsFamily::Windows)),
            ("macOS-15", Some(OsFamily::Macos)),
            ("twin", None),
            ("search", None),
            ("web-01", None),
        ] {
            assert_eq!(os_family("<domain/>", name), family, "{name}");
        }
    }

    #[test]
    fn a_console_is_found() {
        assert!(has_console(
            "<domain><devices><console type='pty' tty='/dev/pts/1'><target port='0'/></console></devices></domain>"
        ));
        assert!(!has_console("<domain><devices/></domain>"));
    }
}
