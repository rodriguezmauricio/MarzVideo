//! "All day" settings shared by the runner (`win::all_day`), the CLI and the app.

/// A new part (its own take) starts every 30 minutes, so a crash loses little.
pub const PART_SECS: u64 = 30 * 60;
/// Below this much free disk space the runner stops (about 2 days of "All day" files).
pub const MIN_FREE_BYTES: u64 = 5 * 1024 * 1024 * 1024;
/// Sentence shown when the runner stops for lack of space.
pub const DISK_LOW: &str = "Less than 5 GB free on the disk. All day recording stopped; every part so far is saved.";

/// `<stamp> All day`, then `<stamp> All day 2`, `3`, ... while `taken` says the name is used.
/// `stamp` is the local time as `YYYY-MM-DD HH.mm`.
pub fn part_name(stamp: &str, taken: impl Fn(&str) -> bool) -> String {
    let base = format!("{stamp} All day");
    if !taken(&base) {
        return base;
    }
    (2u32..).map(|n| format!("{base} {n}")).find(|n| !taken(n)).unwrap_or(base)
}

/// True when a part this old (seconds since it started) should hand over to the next one.
pub fn part_due(age_secs: f64, part_secs: u64) -> bool {
    part_secs > 0 && age_secs >= part_secs as f64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn part_names_count_up_when_taken() {
        assert_eq!(part_name("2026-11-29 09.00", |_| false), "2026-11-29 09.00 All day");
        let taken = ["2026-11-29 09.00 All day", "2026-11-29 09.00 All day 2"];
        assert_eq!(part_name("2026-11-29 09.00", |n| taken.contains(&n)), "2026-11-29 09.00 All day 3");
    }

    #[test]
    fn parts_roll_at_their_length() {
        assert!(!part_due(1799.9, PART_SECS));
        assert!(part_due(1800.0, PART_SECS));
        assert!(!part_due(1e9, 0), "0 never rolls");
    }
}
