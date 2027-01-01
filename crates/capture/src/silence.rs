//! Silence alarm for the voice. The mic level is measured every 50 ms (peak of the last 50 ms,
//! 0 to 1). A working mic in a quiet room still shows a few bits of noise; a level of exactly zero
//! for a whole minute while the mic is not muted and the recording is not paused means the
//! device is lost or asleep. `MicHealth` keeps the numbers that go into `project.json`.

use serde::{Deserialize, Serialize};

/// Zero sound for this long raises the alarm.
pub const SILENCE_ALARM_MS: u64 = 60_000;
/// Below this peak the mic counts as "zero" (one bit of a 16-bit sample is 0.00003).
pub const ZERO_LEVEL: f32 = 0.000_01;

/// The sentence shown on the bar.
pub const SILENT_MIC: &str = "The microphone has sent no sound for a minute. Check the headset or the mute.";

/// What a part says about its mic, written under `tracks.mic.health` in `project.json`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MicHealth {
    /// Seconds the mic device was gone (reconnecting).
    pub lost_seconds: f64,
    /// Seconds the mic was muted.
    pub muted_seconds: f64,
    /// Loudest peak heard, 0 to 1 (0 = nothing was ever heard).
    pub peak: f32,
    /// Times the one-minute silence alarm went off.
    pub silent_alarms: u32,
}

/// Fed once per level reading.
#[derive(Debug, Default)]
pub struct SilenceWatch {
    zero_ms: u64,
    alarmed: bool,
    lost_ms: u64,
    muted_ms: u64,
    peak: f32,
    alarms: u32,
}

impl SilenceWatch {
    /// One reading: the `level` (0 to 1) and how long it covers. Returns true once when the
    /// alarm should be raised (again only after sound came back).
    pub fn feed(&mut self, level: f32, dt_ms: u64, muted: bool, paused: bool, lost: bool) -> bool {
        if lost {
            self.lost_ms += dt_ms;
        }
        if muted {
            self.muted_ms += dt_ms;
        }
        if muted || paused || lost {
            self.zero_ms = 0;
            return false;
        }
        self.peak = self.peak.max(level);
        if level > ZERO_LEVEL {
            self.zero_ms = 0;
            self.alarmed = false;
            return false;
        }
        self.zero_ms += dt_ms;
        if self.zero_ms >= SILENCE_ALARM_MS && !self.alarmed {
            self.alarmed = true;
            self.alarms += 1;
            return true;
        }
        false
    }

    pub fn health(&self) -> MicHealth {
        MicHealth {
            lost_seconds: self.lost_ms as f64 / 1000.0,
            muted_seconds: self.muted_ms as f64 / 1000.0,
            peak: self.peak,
            silent_alarms: self.alarms,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_zero_stream_raises_the_alarm_at_sixty_seconds() {
        let mut w = SilenceWatch::default();
        let mut at = None;
        for i in 0..1400u64 {
            if w.feed(0.0, 50, false, false, false) {
                at = Some(i);
            }
        }
        // 1200 readings of 50 ms = 60 s: the alarm is the 1200th reading (index 1199), once.
        assert_eq!(at, Some(1199));
        assert_eq!(w.health().silent_alarms, 1, "raised once, not every reading");
    }

    #[test]
    fn a_normal_stream_never_raises_it() {
        let mut w = SilenceWatch::default();
        for i in 0..20_000u64 {
            let level = if i % 40 == 0 { 0.2 } else { 0.0005 };
            assert!(!w.feed(level, 50, false, false, false));
        }
        assert!(w.health().peak >= 0.2);
    }

    #[test]
    fn sound_in_the_middle_restarts_the_minute() {
        let mut w = SilenceWatch::default();
        for _ in 0..1100 {
            assert!(!w.feed(0.0, 50, false, false, false));
        }
        assert!(!w.feed(0.01, 50, false, false, false));
        for _ in 0..1100 {
            assert!(!w.feed(0.0, 50, false, false, false), "the count started again");
        }
    }

    #[test]
    fn muted_paused_and_lost_never_count_as_silence() {
        for (muted, paused, lost) in [(true, false, false), (false, true, false), (false, false, true)] {
            let mut w = SilenceWatch::default();
            for _ in 0..5000 {
                assert!(!w.feed(0.0, 50, muted, paused, lost));
            }
        }
    }

    #[test]
    fn the_alarm_can_ring_again_after_sound_returns() {
        let mut w = SilenceWatch::default();
        let mut rings = 0;
        for _ in 0..1300 {
            rings += u32::from(w.feed(0.0, 50, false, false, false));
        }
        w.feed(0.3, 50, false, false, false);
        for _ in 0..1300 {
            rings += u32::from(w.feed(0.0, 50, false, false, false));
        }
        assert_eq!(rings, 2);
        assert_eq!(w.health().silent_alarms, 2);
    }

    #[test]
    fn health_counts_lost_and_muted_seconds() {
        let mut w = SilenceWatch::default();
        for _ in 0..40 {
            w.feed(0.0, 50, false, false, true); // 2 s lost
        }
        for _ in 0..100 {
            w.feed(0.0, 50, true, false, false); // 5 s muted
        }
        let h = w.health();
        assert_eq!((h.lost_seconds, h.muted_seconds, h.peak), (2.0, 5.0, 0.0));
    }
}
