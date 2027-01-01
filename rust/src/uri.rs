// ABOUTME: What a libvirt URI says about the host it points at.
// ABOUTME: It also hides the credentials, which a URI may carry.

use std::collections::HashSet;

/// Split a URI into its scheme, authority and the rest.
///
/// The authority ends at the first slash, question mark or hash after `://`.
pub(crate) fn split_authority(uri: &str) -> Option<(&str, &str, &str)> {
    let (scheme, rest) = uri.split_once("://")?;
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    Some((scheme, &rest[..end], &rest[end..]))
}

/// The host of an authority, without its user and port.
pub(crate) fn host(authority: &str) -> &str {
    let authority = authority
        .rsplit_once('@')
        .map_or(authority, |(_, host)| host);
    if let Some(rest) = authority.strip_prefix('[') {
        let end = rest.find(']').map_or(authority.len(), |end| end + 2);
        &authority[..end]
    } else {
        authority
            .rsplit_once(':')
            .map_or(authority, |(host, _)| host)
    }
}

/// Whether the URI points at the machine libvirt-top runs on.
///
/// A URI without a host in it, such as `qemu:///system`, is local. One with
/// a host, such as `qemu+ssh://server/system`, is not. A user or a port in
/// the authority does not change that.
pub fn is_local(uri: &str) -> bool {
    let Some((_, authority, _)) = split_authority(uri) else {
        return true;
    };
    let host = host(authority);
    host.is_empty() || matches!(host, "localhost" | "127.0.0.1" | "[::1]")
}

/// The name of the host, short enough for a column.
///
/// `qemu:///system` becomes `system` and `qemu+ssh://server/system` becomes
/// `server/system`. The containers of this host are on `lxc:///system`, which
/// becomes `lxc` so it is not the `system` of the VMs.
pub fn short(uri: &str) -> String {
    if let Some(number) = uri.strip_prefix("lxc:///system") {
        return format!("lxc{number}");
    }
    let rest = uri.split_once("://").map_or(uri, |(_, rest)| rest);
    let rest = rest.trim_start_matches('/');
    if rest.is_empty() {
        return uri.to_string();
    }
    rest.to_string()
}

/// The URI without its credentials.
///
/// A URI may carry a user and a password, which must never end up on the
/// screen, in a file or in a metric label. Only the authority is redacted,
/// so an `@` in the path or the query is left alone.
pub fn redact(uri: &str) -> String {
    let Some((scheme, authority, rest)) = split_authority(uri) else {
        return uri.to_string();
    };
    match authority.rsplit_once('@') {
        Some((_credentials, host)) => format!("{scheme}://***@{host}{rest}"),
        None => uri.to_string(),
    }
}

/// Safe labels for the configured connections, in the same order as their URIs.
/// Number each connection when redaction would otherwise make labels collide.
pub fn connection_labels(uris: &[String]) -> Vec<String> {
    let labels: Vec<_> = uris.iter().map(|uri| redact(uri)).collect();
    let distinct: HashSet<_> = labels.iter().collect();
    if distinct.len() == labels.len() {
        return labels;
    }

    labels
        .into_iter()
        .enumerate()
        .map(|(index, label)| format!("{label} [{}]", index + 1))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_uri_without_a_host_is_local() {
        assert!(is_local("qemu:///system"));
        assert!(is_local("test:///default"));
        assert!(is_local("qemu+unix:///system?socket=/tmp/sock"));
    }

    #[test]
    fn a_uri_with_a_host_is_not_local() {
        assert!(!is_local("qemu+ssh://server/system"));
        assert!(!is_local("qemu+ssh://user@server/system"));
    }

    #[test]
    fn a_user_and_a_port_do_not_make_a_host_remote() {
        assert!(is_local("qemu+ssh://root@localhost/system"));
        assert!(is_local("qemu+ssh://localhost:22/system"));
        assert!(is_local("qemu+ssh://[::1]/system"));
        assert!(is_local("qemu+ssh://[::1]:22/system"));
        assert!(is_local("qemu+ssh://root@127.0.0.1/system"));
        assert!(!is_local("qemu+ssh://user@server/system"));
    }

    #[test]
    fn a_host_gets_a_short_name() {
        assert_eq!(short("qemu:///system"), "system");
        assert_eq!(short("qemu+ssh://server/system"), "server/system");
        assert_eq!(short("test:///default"), "default");
    }

    #[test]
    fn the_credentials_are_hidden() {
        let uri = format!("qemu+ssh://{}:{}@server/system", "user", "secret");
        assert_eq!(redact(&uri), "qemu+ssh://***@server/system");
        assert_eq!(redact("qemu:///system"), "qemu:///system");
        assert_eq!(redact("test:///default"), "test:///default");
    }

    #[test]
    fn a_uri_without_a_scheme_is_kept() {
        assert_eq!(redact("not a uri"), "not a uri");
    }

    #[test]
    fn only_the_authority_is_redacted() {
        assert_eq!(
            redact("qemu+ssh://server/system?keyfile=/home/a@b/id"),
            "qemu+ssh://server/system?keyfile=/home/a@b/id"
        );
        assert_eq!(
            redact("qemu+ssh://server/system/path@name"),
            "qemu+ssh://server/system/path@name"
        );
        assert_eq!(redact("qemu:///system"), "qemu:///system");
    }

    #[test]
    fn a_password_with_an_at_sign_is_hidden() {
        assert_eq!(
            redact("qemu+ssh://user:pa@ss@host/system"),
            "qemu+ssh://***@host/system"
        );
    }

    #[test]
    fn a_local_container_connection_is_told_apart_from_the_vms() {
        assert_eq!(short("lxc:///system"), "lxc");
        assert_eq!(short("lxc:///system [2]"), "lxc [2]");
        assert_eq!(short("lxc+ssh://server/system"), "server/system");
    }
}
