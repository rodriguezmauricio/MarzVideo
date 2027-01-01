//! "All day stopped at 04:25: reason": the last time an All day ended without the person pressing
//! Stop. It is kept in a small file in the app data folder so Home can show it after a restart
//! and keeps showing it until the person closes it.

use crate::log::LocalTime;
use crate::project::write_atomic;
use serde::{Deserialize, Serialize};
use std::path::Path;

/// File name inside the app data folder.
pub const FILE: &str = "last-stop.json";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StopNote {
    /// Local date and time, `2027-01-01 04:25`.
    pub at: String,
    /// Local clock only, `04:25`.
    pub clock: String,
    /// Why, in a sentence for a person.
    pub reason: String,
    /// Parts saved before it stopped.
    pub parts: usize,
    /// True once the person closed the line on Home.
    pub seen: bool,
}

impl StopNote {
    pub fn new(t: &LocalTime, reason: &str, parts: usize) -> StopNote {
        StopNote { at: format!("{} {}", t.date(), t.clock()), clock: t.clock(), reason: reason.trim().to_string(), parts, seen: false }
    }

    /// The line shown on Home and in the message box.
    pub fn sentence(&self) -> String {
        let reason = self.reason.trim_end_matches('.');
        format!("All day stopped at {}: {reason}.", self.clock)
    }
}

/// Keep `note` as the last stop (replaces an older one).
pub fn save(dir: &Path, note: &StopNote) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let text = serde_json::to_string_pretty(note).map_err(std::io::Error::other)?;
    write_atomic(dir, FILE, &text)
}

/// The last stop that the person has not closed yet.
pub fn unseen(dir: &Path) -> Option<StopNote> {
    let text = std::fs::read_to_string(dir.join(FILE)).ok()?;
    let note: StopNote = serde_json::from_str(&text).ok()?;
    (!note.seen).then_some(note)
}

/// The person closed the line. Nothing is shown again until the next stop.
pub fn dismiss(dir: &Path) -> std::io::Result<()> {
    let Ok(text) = std::fs::read_to_string(dir.join(FILE)) else { return Ok(()) };
    let Ok(mut note) = serde_json::from_str::<StopNote>(&text) else { return Ok(()) };
    note.seen = true;
    save(dir, &note)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(h: u32, m: u32) -> LocalTime {
        LocalTime { year: 2027, month: 1, day: 1, hour: h, minute: m, second: 9, milli: 0 }
    }

    fn tmp(name: &str) -> std::path::PathBuf {
        let p = std::env::temp_dir().join(format!("marz-stopnote-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        p
    }

    #[test]
    fn the_reason_survives_a_restart_and_reads_as_a_sentence() {
        let dir = tmp("restart");
        save(&dir, &StopNote::new(&at(4, 25), "Less than 5 GB free on the disk.", 16)).unwrap();
        // A new run of the app reads it back.
        let note = unseen(&dir).expect("kept on disk");
        assert_eq!(note.sentence(), "All day stopped at 04:25: Less than 5 GB free on the disk.");
        assert_eq!(note.at, "2027-01-01 04:25");
        assert_eq!(note.parts, 16);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn it_stays_until_the_person_closes_it_and_then_stays_closed() {
        let dir = tmp("dismiss");
        save(&dir, &StopNote::new(&at(4, 25), "The encoder stopped.", 3)).unwrap();
        assert!(unseen(&dir).is_some());
        assert!(unseen(&dir).is_some(), "reading does not close it");
        dismiss(&dir).unwrap();
        assert!(unseen(&dir).is_none());
        // A newer stop shows again.
        save(&dir, &StopNote::new(&at(6, 0), "The screen could not start.", 1)).unwrap();
        assert_eq!(unseen(&dir).unwrap().clock, "06:00");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn nothing_saved_or_a_broken_file_shows_nothing() {
        let dir = tmp("none");
        assert!(unseen(&dir).is_none());
        dismiss(&dir).unwrap();
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(FILE), "not json").unwrap();
        assert!(unseen(&dir).is_none());
        dismiss(&dir).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
