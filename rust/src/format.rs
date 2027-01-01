// ABOUTME: Human-readable formatting for the one-shot table output.
// ABOUTME: Sizes use binary units; rates use decimal units; missing is n/a.

/// Format a byte count with binary units, one decimal place above bytes.
pub fn bytes(value: u64) -> String {
    const UNITS: [&str; 6] = ["B", "KiB", "MiB", "GiB", "TiB", "PiB"];
    let mut size = value as f64;
    let mut unit = 0;
    while size >= 1024.0 && unit < UNITS.len() - 1 {
        size /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{value} B")
    } else {
        format!("{size:.1} {}", UNITS[unit])
    }
}

/// Format a rate in bytes per second, or `n/a` when it is unknown.
pub fn rate(value: Option<f64>) -> String {
    const UNITS: [&str; 5] = ["B/s", "KB/s", "MB/s", "GB/s", "TB/s"];
    match value {
        Some(value) => {
            let mut size = value;
            let mut unit = 0;
            while size.abs() >= 1000.0 && unit < UNITS.len() - 1 {
                size /= 1000.0;
                unit += 1;
            }
            format!("{size:.1}{}", UNITS[unit])
        }
        None => "n/a".to_string(),
    }
}

/// Format two sizes against each other, e.g. "2.0 GiB/8.0 GiB".
pub fn pair(first: Option<u64>, second: u64) -> String {
    match first {
        Some(first) => format!("{}/{}", bytes(first), bytes(second)),
        None => format!("n/a/{}", bytes(second)),
    }
}

/// Format a byte count with binary units, short: "2.0G".
pub fn bytes_short(value: u64) -> String {
    const UNITS: [&str; 6] = ["B", "K", "M", "G", "T", "P"];
    let mut size = value as f64;
    let mut unit = 0;
    while size >= 1024.0 && unit < UNITS.len() - 1 {
        size /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{value}B")
    } else {
        format!("{size:.1}{}", UNITS[unit])
    }
}

/// A short byte count that may be missing: "2.0G" or "-".
pub fn bytes_short_or_dash(value: Option<u64>) -> String {
    value.map(bytes_short).unwrap_or_else(|| "-".to_string())
}

/// A byte count with binary units, as tight as possible: "2.0G" or "20G".
pub fn bytes_tight(value: u64) -> String {
    const UNITS: [&str; 6] = ["B", "K", "M", "G", "T", "P"];
    let mut size = value as f64;
    let mut unit = 0;
    while size >= 1024.0 && unit < UNITS.len() - 1 {
        size /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{value}B")
    } else if size >= 10.0 {
        format!("{size:.0}{}", UNITS[unit])
    } else {
        format!("{size:.1}{}", UNITS[unit])
    }
}

/// A tight byte count that may be missing: "2.0G" or "-".
pub fn bytes_tight_or_dash(value: Option<u64>) -> String {
    value.map(bytes_tight).unwrap_or_else(|| "-".to_string())
}

/// Two sizes against each other, short: "2.0G/8.0G".
pub fn pair_short(first: Option<u64>, second: u64) -> String {
    match first {
        Some(first) => format!("{}/{}", bytes_short(first), bytes_short(second)),
        None => format!("n/a/{}", bytes_short(second)),
    }
}

/// Format a duration in milliseconds, or `n/a` when it is unknown.
pub fn millis(value: Option<f64>) -> String {
    match value {
        Some(value) => format!("{value:.1} ms"),
        None => "n/a".to_string(),
    }
}

/// Whether a filesystem of the guest is nearly full.
pub fn is_full(used: Option<u64>, total: Option<u64>) -> bool {
    match (used, total) {
        (Some(used), Some(total)) if total > 0 => u128::from(used) * 10 >= u128::from(total) * 9,
        _ => false,
    }
}

/// How long ago something happened, in a short form.
pub fn ago(at_ms: u64, now_ms: u64) -> String {
    let seconds = now_ms.saturating_sub(at_ms) / 1000;
    if seconds < 60 {
        format!("{seconds}s")
    } else if seconds < 3600 {
        format!("{}m", seconds / 60)
    } else if seconds < 86_400 {
        format!("{}h", seconds / 3600)
    } else {
        format!("{}d", seconds / 86_400)
    }
}

/// Format a rate in bytes per second, short: "1.2K".
pub fn rate_compact(value: Option<f64>) -> String {
    const UNITS: [&str; 5] = ["B", "K", "M", "G", "T"];
    match value {
        Some(value) => {
            let mut size = value;
            let mut unit = 0;
            while size.abs() >= 1000.0 && unit < UNITS.len() - 1 {
                size /= 1000.0;
                unit += 1;
            }
            format!("{size:.1}{}", UNITS[unit])
        }
        None => "n/a".to_string(),
    }
}

/// Format a CPU percentage, or `n/a` when it is unknown.
pub fn percent(value: Option<f64>) -> String {
    match value {
        Some(value) => format!("{value:.1}%"),
        None => "n/a".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bytes_uses_binary_units() {
        assert_eq!(bytes(0), "0 B");
        assert_eq!(bytes(512), "512 B");
        assert_eq!(bytes(1536), "1.5 KiB");
        assert_eq!(bytes(8 * 1024 * 1024 * 1024), "8.0 GiB");
    }

    #[test]
    fn rate_uses_decimal_units() {
        assert_eq!(rate(Some(0.0)), "0.0B/s");
        assert_eq!(rate(Some(999.0)), "999.0B/s");
        assert_eq!(rate(Some(1500.0)), "1.5KB/s");
        assert_eq!(rate(Some(2_500_000.0)), "2.5MB/s");
    }

    #[test]
    fn rate_shows_a_placeholder_when_unknown() {
        assert_eq!(rate(None), "n/a");
    }

    #[test]
    fn used_memory_is_shown_against_the_maximum() {
        assert_eq!(pair(Some(1_073_741_824), 4_294_967_296), "1.0 GiB/4.0 GiB");
        assert_eq!(pair(None, 4_294_967_296), "n/a/4.0 GiB");
    }

    #[test]
    fn a_missing_size_is_a_dash() {
        assert_eq!(bytes_short_or_dash(Some(1_073_741_824)), "1.0G");
        assert_eq!(bytes_short_or_dash(None), "-");
    }

    #[test]
    fn a_tight_size_drops_the_decimal_above_ten() {
        assert_eq!(bytes_tight(512 * 1024 * 1024), "512M");
        assert_eq!(bytes_tight(1_073_741_824), "1.0G");
        assert_eq!(bytes_tight(20 * 1024 * 1024 * 1024), "20G");
        assert_eq!(bytes_tight_or_dash(Some(100 * 1024 * 1024 * 1024)), "100G");
        assert_eq!(bytes_tight_or_dash(None), "-");
    }

    #[test]
    fn percent_shows_a_placeholder_when_unknown() {
        assert_eq!(percent(Some(12.34)), "12.3%");
        assert_eq!(percent(Some(0.0)), "0.0%");
        assert_eq!(percent(None), "n/a");
    }

    #[test]
    fn a_filesystem_is_full_at_ninety_percent() {
        assert!(!is_full(Some(89), Some(100)));
        assert!(is_full(Some(90), Some(100)));
    }

    #[test]
    fn a_filesystem_without_both_sizes_is_not_full() {
        assert!(!is_full(None, Some(100)));
        assert!(!is_full(Some(90), None));
        assert!(!is_full(None, None));
    }

    #[test]
    fn a_filesystem_with_no_total_is_not_full() {
        assert!(!is_full(Some(0), Some(0)));
        assert!(!is_full(Some(90), Some(0)));
    }

    #[test]
    fn a_filesystem_that_is_over_its_total_is_full() {
        assert!(is_full(Some(101), Some(100)));
    }

    #[test]
    fn very_large_sizes_do_not_overflow() {
        let total = u64::MAX;
        let used = total - total / 10;

        assert!(is_full(Some(used), Some(total)));
        assert!(!is_full(Some(u64::MAX / 2), Some(total)));
    }
}
