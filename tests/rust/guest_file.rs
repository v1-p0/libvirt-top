// ABOUTME: End-to-end test of reading a guest file through the agent.
// ABOUTME: libvirt's test driver cannot answer the agent, so the test needs a real one.

use libvirt_top::libvirt::LibvirtSource;

#[test]
#[ignore = "needs the agent file text in the guest: run it with make e2e-host FILE_PATH"]
fn a_guest_file_is_read_through_the_agent() {
    let uri =
        std::env::var("LIBVIRT_TOP_E2E_URI").expect("set LIBVIRT_TOP_E2E_URI to a libvirt URI");
    let domain =
        std::env::var("LIBVIRT_TOP_E2E_DOMAIN").expect("set LIBVIRT_TOP_E2E_DOMAIN to a domain");
    let path = std::env::var("LIBVIRT_TOP_E2E_FILE")
        .expect("set LIBVIRT_TOP_E2E_FILE to a path in the guest");
    let source = LibvirtSource::open(&uri, true).expect("open the host");

    let info = source
        .meminfo_of(&domain, &path)
        .unwrap_or_else(|error| panic!("{domain}: {error}"));

    // The fixture has swap, with some of it in use.
    assert!(info.swap_total_bytes.is_some(), "no swap total: {info:?}");
    assert!(info.swap_free_bytes.is_some(), "no swap free: {info:?}");
    assert!(info.total_bytes.is_some(), "no memory total: {info:?}");
    println!("{info:?}");
}
