//! When a sound device goes away (Bluetooth switch, a call app taking the mic, USB power save)
//! the capture thread keeps the file running with silence and tries to open the device again.
//! This is the timing rule for those tries, with no Windows in it, so it is tested with a fake
//! device. Times are milliseconds on any steady clock.

/// Try every second for the first half minute, then every 5 seconds.
pub fn retry_after_ms(tries: u32) -> u64 {
    if tries < 30 { 1_000 } else { 5_000 }
}

/// Where the reconnect stands.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct Reconnect {
    lost_at: Option<u64>,
    next_try: u64,
    tries: u32,
}

impl Reconnect {
    pub fn is_lost(&self) -> bool {
        self.lost_at.is_some()
    }

    pub fn tries(&self) -> u32 {
        self.tries
    }

    /// The device went away at `now`. The first try comes after one second.
    pub fn lost(&mut self, now: u64) {
        if self.lost_at.is_none() {
            self.lost_at = Some(now);
            self.tries = 0;
            self.next_try = now + retry_after_ms(0);
        }
    }

    /// True when it is time to open the device again.
    pub fn due(&self, now: u64) -> bool {
        self.lost_at.is_some() && now >= self.next_try
    }

    /// The open failed: wait longer before the next try.
    pub fn failed(&mut self, now: u64) {
        self.tries += 1;
        self.next_try = now + retry_after_ms(self.tries);
    }

    /// The device is back. Returns how long it was gone, in milliseconds.
    pub fn back(&mut self, now: u64) -> u64 {
        let gone = self.lost_at.take().map_or(0, |t| now.saturating_sub(t));
        self.tries = 0;
        gone
    }
}

/// A mic picked as "Windows default" follows the default: true when Windows now has another
/// default than the one that is open. A mic picked by name never moves.
pub fn follows_default(picked: Option<&str>, open_id: &str, default_id: Option<&str>) -> bool {
    picked.is_none() && default_id.is_some_and(|d| d != open_id)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A device that fails its first `errors_after` opens after it was lost, then works.
    fn run(fail_opens: u32, ticks_of_100ms: u64) -> (Reconnect, Option<(u64, u64)>) {
        let mut r = Reconnect::default();
        let mut opens = 0;
        let mut back = None;
        for i in 0..ticks_of_100ms {
            let now = i * 100;
            if i == 10 {
                r.lost(now); // the device drops one second in
            }
            if r.due(now) {
                opens += 1;
                if opens > fail_opens {
                    back = Some((now, r.back(now)));
                    break;
                }
                r.failed(now);
            }
        }
        (r, back)
    }

    #[test]
    fn a_device_that_errors_once_comes_back_after_two_seconds() {
        let (r, back) = run(1, 600);
        let (at, gone) = back.expect("it reconnected");
        assert_eq!(at, 3_000, "lost at 1000, first try 2000 fails, second try 3000 works");
        assert_eq!(gone, 2_000);
        assert!(!r.is_lost());
    }

    #[test]
    fn it_tries_forever_and_slows_down() {
        let (r, back) = run(u32::MAX, 36_000);
        assert!(back.is_none());
        assert!(r.is_lost());
        // 30 tries one second apart, then one every 5 seconds for the rest of the hour.
        assert!(r.tries() > 600 && r.tries() < 800, "{}", r.tries());
    }

    #[test]
    fn a_second_loss_while_already_lost_does_not_reset_the_clock() {
        let mut r = Reconnect::default();
        r.lost(1_000);
        r.lost(9_000);
        assert_eq!(r.back(10_000), 9_000);
    }

    #[test]
    fn the_windows_default_is_followed_but_a_named_mic_is_not() {
        assert!(follows_default(None, "usb-mic", Some("headset")));
        assert!(!follows_default(None, "usb-mic", Some("usb-mic")));
        assert!(!follows_default(None, "usb-mic", None));
        assert!(!follows_default(Some("usb-mic"), "usb-mic", Some("headset")));
    }
}
