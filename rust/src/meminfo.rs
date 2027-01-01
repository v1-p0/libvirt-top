// ABOUTME: The guest's /proc/meminfo, read through the QEMU guest agent.
// ABOUTME: Only the numbers are kept, because the guest controls the rest.

/// The lines of /proc/meminfo that libvirt-top uses.
///
/// A kernel keeps the file short, but the guest controls it, so parsing stops
/// after a fixed number of lines.
const MAX_LINES: usize = 256;

/// What /proc/meminfo says about the memory and swap of a guest.
///
/// The sizes are bytes. A value is absent when the guest did not report it,
/// which is what an old kernel does for MemAvailable.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MemInfo {
    /// The memory the guest has, `MemTotal`.
    pub total_bytes: Option<u64>,
    /// The memory that is completely unused, `MemFree`.
    pub free_bytes: Option<u64>,
    /// The memory the guest can give to a new workload, `MemAvailable`.
    pub available_bytes: Option<u64>,
    /// The memory used for block device buffers, `Buffers`.
    pub buffers_bytes: Option<u64>,
    /// The memory used for the page cache, `Cached`.
    pub cached_bytes: Option<u64>,
    /// The reclaimable slab, `SReclaimable`, which `free` counts as cache.
    pub reclaimable_bytes: Option<u64>,
    /// The memory shared between processes, `Shmem`.
    pub shared_bytes: Option<u64>,
    /// The size of the guest's swap, `SwapTotal`.
    pub swap_total_bytes: Option<u64>,
    /// The part of the swap that is unused, `SwapFree`.
    pub swap_free_bytes: Option<u64>,
}

impl MemInfo {
    /// The memory `free` counts as buff/cache.
    pub fn cache_bytes(&self) -> Option<u64> {
        let buffers = self.buffers_bytes?;
        let cached = self.cached_bytes?;
        Some(
            buffers
                .saturating_add(cached)
                .saturating_add(self.reclaimable_bytes.unwrap_or(0)),
        )
    }

    /// The memory `free` counts as used.
    ///
    /// This leaves out free memory and the reclaimable cache, like `free`
    /// does, rather than counting the cache as used.
    pub fn used_bytes(&self) -> Option<u64> {
        let total = self.total_bytes?;
        let free = self.free_bytes?;
        let cache = self.cache_bytes()?;
        Some(total.saturating_sub(free).saturating_sub(cache))
    }

    /// The part of the swap that is in use.
    pub fn swap_used_bytes(&self) -> Option<u64> {
        Some(self.swap_total_bytes?.saturating_sub(self.swap_free_bytes?))
    }

    /// Whether the guest reported nothing at all.
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

/// Read the values libvirt-top uses out of /proc/meminfo.
///
/// Every value in the file is in KiB. A line that is malformed, has a size
/// that does not fit or is not one of the lines libvirt-top uses is skipped, so a
/// strange guest cannot break the rest of the report.
pub fn parse(text: &str) -> MemInfo {
    let mut info = MemInfo::default();

    for line in text.lines().take(MAX_LINES) {
        let Some((key, rest)) = line.split_once(':') else {
            continue;
        };
        let mut fields = rest.split_whitespace();
        let Some(value) = fields.next() else {
            continue;
        };
        // Every size libvirt-top uses is in KiB. A line in another unit is not
        // something the kernel writes, so it is not guessed at.
        if fields.next() != Some("kB") {
            continue;
        }
        let Ok(kib) = value.parse::<u64>() else {
            continue;
        };
        let Some(bytes) = kib.checked_mul(1024) else {
            continue;
        };
        match key {
            "MemTotal" => info.total_bytes = Some(bytes),
            "MemFree" => info.free_bytes = Some(bytes),
            "MemAvailable" => info.available_bytes = Some(bytes),
            "Buffers" => info.buffers_bytes = Some(bytes),
            "Cached" => info.cached_bytes = Some(bytes),
            "SReclaimable" => info.reclaimable_bytes = Some(bytes),
            "Shmem" => info.shared_bytes = Some(bytes),
            "SwapTotal" => info.swap_total_bytes = Some(bytes),
            "SwapFree" => info.swap_free_bytes = Some(bytes),
            _ => {}
        }
    }

    info
}

/// Decode the base64 the guest agent uses for a file chunk.
///
/// The guest agent sends standard base64. Whitespace is ignored and padding
/// may be missing, because neither changes the bytes.
pub fn decode_base64(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() / 4 * 3);
    let mut buffer: u32 = 0;
    let mut bits = 0;

    for byte in text.bytes() {
        if byte == b'=' {
            break;
        }
        let value = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'\n' | b'\r' | b' ' | b'\t' => continue,
            _ => return None,
        };
        buffer = (buffer << 6) | u32::from(value);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buffer >> bits) as u8);
            buffer &= (1 << bits) - 1;
        }
    }

    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MEMINFO: &str = "\
MemTotal:        6080123 kB
MemFree:         1987654 kB
MemAvailable:    5033164 kB
Buffers:          123456 kB
Cached:          3210000 kB
SwapCached:            0 kB
Active:          2500000 kB
Inactive:        2100000 kB
SwapTotal:       6291456 kB
SwapFree:        6249670 kB
Shmem:              3174 kB
SReclaimable:     234567 kB
SUnreclaim:        12345 kB
";

    #[test]
    fn the_memory_and_swap_numbers_are_read() {
        let info = parse(MEMINFO);

        assert_eq!(info.total_bytes, Some(6_080_123 * 1024));
        assert_eq!(info.free_bytes, Some(1_987_654 * 1024));
        assert_eq!(info.available_bytes, Some(5_033_164 * 1024));
        assert_eq!(info.buffers_bytes, Some(123_456 * 1024));
        assert_eq!(info.cached_bytes, Some(3_210_000 * 1024));
        assert_eq!(info.reclaimable_bytes, Some(234_567 * 1024));
        assert_eq!(info.shared_bytes, Some(3_174 * 1024));
        assert_eq!(info.swap_total_bytes, Some(6_291_456 * 1024));
        assert_eq!(info.swap_free_bytes, Some(6_249_670 * 1024));
    }

    #[test]
    fn the_derived_numbers_match_free() {
        let info = parse(MEMINFO);

        assert_eq!(
            info.cache_bytes(),
            Some((123_456 + 3_210_000 + 234_567) * 1024)
        );
        assert_eq!(
            info.used_bytes(),
            Some((6_080_123 - 1_987_654 - 123_456 - 3_210_000 - 234_567) * 1024)
        );
        assert_eq!(info.swap_used_bytes(), Some((6_291_456 - 6_249_670) * 1024));
    }

    #[test]
    fn an_old_kernel_without_mem_available_is_fine() {
        let info = parse(
            "\
MemTotal: 1024 kB
MemFree: 512 kB
Buffers: 64 kB
Cached: 128 kB
",
        );

        assert_eq!(info.total_bytes, Some(1024 * 1024));
        assert_eq!(info.available_bytes, None);
        assert_eq!(info.used_bytes(), Some((1024 - 512 - 64 - 128) * 1024));
    }

    #[test]
    fn malformed_lines_and_unknown_keys_are_skipped() {
        let info = parse(
            "\
not a line
MemTotal: not-a-number kB
MemFree: 999999999999999999999 kB
MemAvailable: 12 MiB
HugePages_Total: 0
",
        );

        assert_eq!(info, MemInfo::default());
    }

    #[test]
    fn sizes_that_do_not_fit_are_skipped() {
        let info = parse("MemTotal: 18446744073709551615 kB\n");

        assert_eq!(info.total_bytes, None);
    }

    #[test]
    fn base64_is_decoded() {
        assert_eq!(decode_base64("aGVsbG8="), Some(b"hello".to_vec()));
        assert_eq!(decode_base64("aGVs bG8\n"), Some(b"hello".to_vec()));
        assert_eq!(decode_base64(""), Some(Vec::new()));
    }

    #[test]
    fn bad_base64_is_rejected() {
        assert_eq!(decode_base64("a*b"), None);
    }
}
