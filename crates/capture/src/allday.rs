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

/// Seconds to wait after the `failures`-th failed start (1, 2, 5, 10, then every 30).
pub fn retry_delay_secs(failures: u32) -> u64 {
    match failures {
        0 | 1 => 1,
        2 => 2,
        3 => 5,
        4 => 10,
        _ => 30,
    }
}

/// Something the person (and the log) should hear about the hand-over.
#[derive(Debug, Clone, PartialEq)]
pub enum HandOverNote {
    /// The next part did not start; it is tried again in `retry_secs`.
    Lost { error: String, retry_secs: u64 },
    /// Still failing: said again every tenth try so a long outage stays visible.
    StillLost { tries: u32, error: String },
    /// The next part records again after a gap of `gap_secs`.
    Back { gap_secs: f64 },
}

/// The hand-over from one part to the next, as a small state machine with no clock of its own
/// (`now` is seconds on any steady clock). A start that fails is tried again later, forever:
/// only the disk running low and the person's Stop end the day.
#[derive(Debug, Default, Clone)]
pub struct HandOver {
    failures: u32,
    first_failure: Option<f64>,
    next_try: f64,
}

impl HandOver {
    pub fn failures(&self) -> u32 {
        self.failures
    }

    /// True when a start may be tried now.
    pub fn may_try(&self, now: f64) -> bool {
        now >= self.next_try
    }

    /// The start failed. Returns what to say.
    pub fn failed(&mut self, now: f64, error: &str) -> Vec<HandOverNote> {
        self.failures += 1;
        self.first_failure.get_or_insert(now);
        let wait = retry_delay_secs(self.failures);
        self.next_try = now + wait as f64;
        match self.failures {
            1 => vec![HandOverNote::Lost { error: error.to_string(), retry_secs: wait }],
            n if n % 10 == 1 => vec![HandOverNote::StillLost { tries: n, error: error.to_string() }],
            _ => Vec::new(),
        }
    }

    /// The start worked. Returns the gap when there was one.
    pub fn started(&mut self, now: f64) -> Vec<HandOverNote> {
        let gap = self.first_failure.take().map(|t| now - t);
        self.failures = 0;
        self.next_try = 0.0;
        gap.map(|gap_secs| HandOverNote::Back { gap_secs }).into_iter().collect()
    }
}

/// The wall clock moved further than a tick can explain (the laptop slept). `Some(seconds asleep)`
/// when it jumped more than 10 s past the tick; backwards jumps (time sync) are not a sleep.
pub fn slept_for(last_wall_ms: i64, now_wall_ms: i64, tick_ms: i64) -> Option<u64> {
    let moved = now_wall_ms - last_wall_ms;
    (moved > tick_ms + 10_000).then(|| ((moved - tick_ms) / 1000) as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A fake clock and a part that fails its first `fail_first` starts. Drives `HandOver` the
    /// way the runner does: one call per 250 ms tick.
    fn run_fake_day(fail_first: u32, ticks: u32) -> (HandOver, u32, Vec<HandOverNote>) {
        let mut h = HandOver::default();
        let (mut attempts, mut notes, mut recording) = (0u32, Vec::new(), false);
        for i in 0..ticks {
            let now = f64::from(i) * 0.25;
            if recording || !h.may_try(now) {
                continue;
            }
            attempts += 1;
            if attempts <= fail_first {
                notes.extend(h.failed(now, "no screen frame"));
            } else {
                recording = true;
                notes.extend(h.started(now));
            }
        }
        (h, attempts, notes)
    }

    #[test]
    fn a_part_that_fails_five_times_then_starts_keeps_the_day_alive() {
        let (h, attempts, notes) = run_fake_day(5, 4 * 120);
        assert_eq!(attempts, 6, "five failures, then the sixth try records");
        assert_eq!(h.failures(), 0, "a good start clears the count");
        // 1 + 2 + 5 + 10 + 30 seconds of waiting between the five failures, then the start.
        let gap = notes.iter().find_map(|n| if let HandOverNote::Back { gap_secs } = n { Some(*gap_secs) } else { None }).expect("the gap is reported");
        assert!((gap - 48.0).abs() < 0.3, "gap was {gap}");
        assert!(notes.iter().any(|n| matches!(n, HandOverNote::Lost { .. })), "the first failure is said out loud");
    }

    #[test]
    fn the_runner_never_gives_up() {
        // A full hour of failures: still trying, never a "give up" note.
        let (h, attempts, notes) = run_fake_day(u32::MAX, 4 * 3600);
        assert!(attempts > 100, "{attempts}");
        assert!(h.failures() > 100);
        assert!(!notes.is_empty());
        assert!(notes.iter().all(|n| matches!(n, HandOverNote::Lost { .. } | HandOverNote::StillLost { .. })));
    }

    #[test]
    fn waits_grow_then_settle_at_thirty_seconds() {
        let waits: Vec<u64> = (1..=8).map(retry_delay_secs).collect();
        assert_eq!(waits, vec![1, 2, 5, 10, 30, 30, 30, 30]);
    }

    #[test]
    fn a_long_outage_is_repeated_every_ten_tries_not_every_try() {
        let mut h = HandOver::default();
        let mut said = 0;
        for i in 1..=25u32 {
            said += h.failed(f64::from(i), "x").len();
        }
        assert_eq!(said, 3, "tries 1, 11 and 21");
    }

    #[test]
    fn a_clock_jump_means_the_laptop_slept() {
        // Ticks are 0.25 s apart; the wall clock moved 3 s in the last one: no sleep.
        assert_eq!(slept_for(1_000, 4_000, 250), None);
        // It moved 20 minutes: the laptop slept about that long.
        assert_eq!(slept_for(1_000, 1_000 + 1_200_000, 250), Some(1_199));
        // The clock going backwards (time sync) is not a sleep.
        assert_eq!(slept_for(5_000, 1_000, 250), None);
    }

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
