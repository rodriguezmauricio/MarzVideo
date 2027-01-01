//! One rolling log file per day in the app's data folder: what the recorder did and when.
//!
//! Why it exists: on 2027-01-01 an "All day" stopped at 04:25 and nothing could say why. Every
//! start, part roll, pause, resume, mute, warning, failure and stop is now one line with the local
//! time. Files are `recorder-YYYY-MM-DD.log`; the newest `KEEP_DAYS` days stay and the rest are
//! deleted when the log opens. A day's file stops growing at `MAX_DAY_BYTES` (one last line says so).
//!
//! Before `init` (the CLI, tests) a line goes to stderr only, so nothing that used `eprintln!` is lost.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// Days of log files kept.
pub const KEEP_DAYS: i64 = 7;
/// One day's file stops growing here.
pub const MAX_DAY_BYTES: u64 = 5 * 1024 * 1024;
const PREFIX: &str = "recorder-";
const SUFFIX: &str = ".log";

/// A wall-clock moment in local time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LocalTime {
    pub year: i32,
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
    pub milli: u32,
}

impl LocalTime {
    /// `2027-01-01`.
    pub fn date(&self) -> String {
        format!("{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }

    /// `2027-01-01 04:25:07.123`.
    pub fn stamp(&self) -> String {
        format!("{} {:02}:{:02}:{:02}.{:03}", self.date(), self.hour, self.minute, self.second, self.milli)
    }

    /// `04:25`, for sentences shown to people.
    pub fn clock(&self) -> String {
        format!("{:02}:{:02}", self.hour, self.minute)
    }
}

/// Days since 1970-01-01 of a civil date (proleptic Gregorian).
pub fn days_from_civil(y: i32, m: u32, d: u32) -> i64 {
    let y = i64::from(y) - i64::from(m <= 2);
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (i64::from(m) + 9) % 12;
    let doy = (153 * mp + 2) / 5 + i64::from(d) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The local time now. Windows asks the system clock; elsewhere (tests) it is UTC.
pub fn local_now() -> LocalTime {
    #[cfg(windows)]
    {
        let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
        LocalTime {
            year: i32::from(t.wYear),
            month: u32::from(t.wMonth),
            day: u32::from(t.wDay),
            hour: u32::from(t.wHour),
            minute: u32::from(t.wMinute),
            second: u32::from(t.wSecond),
            milli: u32::from(t.wMilliseconds),
        }
    }
    #[cfg(not(windows))]
    {
        let d = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
        utc_from_unix_ms(d.as_millis() as i64)
    }
}

/// Civil date and time of a Unix time in milliseconds (UTC).
pub fn utc_from_unix_ms(ms: i64) -> LocalTime {
    let secs = ms.div_euclid(1000);
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    // civil_from_days
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = (yoe + era * 400 + i64::from(m <= 2)) as i32;
    LocalTime { year: y, month: m, day: d, hour: (rem / 3600) as u32, minute: (rem % 3600 / 60) as u32, second: (rem % 60) as u32, milli: ms.rem_euclid(1000) as u32 }
}

/// A log folder.
#[derive(Debug, Clone)]
pub struct Logger {
    dir: PathBuf,
}

impl Logger {
    /// Open (create) the folder and delete files older than `KEEP_DAYS` days before `today`.
    pub fn open(dir: &Path, today: &LocalTime) -> std::io::Result<Logger> {
        fs::create_dir_all(dir)?;
        prune(dir, today, KEEP_DAYS);
        Ok(Logger { dir: dir.to_path_buf() })
    }

    /// Path of the file for a day.
    pub fn file_for(&self, t: &LocalTime) -> PathBuf {
        self.dir.join(format!("{PREFIX}{}{SUFFIX}", t.date()))
    }

    /// Append `<stamp> [<kind>] <msg>` to the file of `t`'s day. Never fails the caller.
    pub fn write_at(&self, t: &LocalTime, kind: &str, msg: &str) {
        let path = self.file_for(t);
        let len = fs::metadata(&path).map_or(0, |m| m.len());
        if len > MAX_DAY_BYTES {
            return;
        }
        let line = format!("{} [{kind}] {}\n", t.stamp(), msg.replace(['\r', '\n'], " "));
        let full = len + line.len() as u64 > MAX_DAY_BYTES;
        if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&path) {
            let _ = f.write_all(line.as_bytes());
            if full {
                let _ = writeln!(f, "{} [log] this day's log is full, later lines are dropped", t.stamp());
            }
        }
    }
}

/// Delete `recorder-YYYY-MM-DD.log` files whose day is `keep_days` or more before `today`.
pub fn prune(dir: &Path, today: &LocalTime, keep_days: i64) {
    let now = days_from_civil(today.year, today.month, today.day);
    let Ok(rd) = fs::read_dir(dir) else { return };
    for e in rd.filter_map(Result::ok) {
        let name = e.file_name().to_string_lossy().into_owned();
        let Some(day) = name.strip_prefix(PREFIX).and_then(|n| n.strip_suffix(SUFFIX)) else { continue };
        let mut p = day.split('-');
        let (Some(y), Some(m), Some(d), None) = (p.next(), p.next(), p.next(), p.next()) else { continue };
        let (Ok(y), Ok(m), Ok(d)) = (y.parse::<i32>(), m.parse::<u32>(), d.parse::<u32>()) else { continue };
        if now - days_from_civil(y, m, d) >= keep_days {
            let _ = fs::remove_file(e.path());
        }
    }
}

static GLOBAL: Mutex<Option<Logger>> = Mutex::new(None);

/// Start logging to `dir` (the app calls this once at start). Errors are swallowed: no log is
/// better than no recorder.
pub fn init(dir: &Path) {
    if let Ok(l) = Logger::open(dir, &local_now()) {
        *GLOBAL.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(l);
        event("app", "log opened");
    }
}

/// One line in today's log, and on stderr.
pub fn event(kind: &str, msg: &str) {
    eprintln!("marz-capture: [{kind}] {msg}");
    let g = GLOBAL.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(l) = g.as_ref() {
        l.write_at(&local_now(), kind, msg);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(y: i32, mo: u32, d: u32, h: u32, mi: u32, s: u32) -> LocalTime {
        LocalTime { year: y, month: mo, day: d, hour: h, minute: mi, second: s, milli: 42 }
    }

    fn tmp(name: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("marz-log-test-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&p);
        p
    }

    #[test]
    fn lines_are_written_in_order_with_their_times() {
        let dir = tmp("order");
        let log = Logger::open(&dir, &t(2027, 1, 1, 0, 0, 0)).unwrap();
        log.write_at(&t(2027, 1, 1, 4, 24, 59), "roll", "part closed in 310 ms");
        log.write_at(&t(2027, 1, 1, 4, 25, 2), "failed", "the next part did not start\nscreen locked");
        let text = fs::read_to_string(log.file_for(&t(2027, 1, 1, 0, 0, 0))).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines, vec!["2027-01-01 04:24:59.042 [roll] part closed in 310 ms", "2027-01-01 04:25:02.042 [failed] the next part did not start screen locked"]);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_new_day_is_a_new_file() {
        let dir = tmp("days");
        let log = Logger::open(&dir, &t(2027, 1, 1, 0, 0, 0)).unwrap();
        log.write_at(&t(2027, 1, 1, 23, 59, 59), "a", "x");
        log.write_at(&t(2027, 1, 2, 0, 0, 1), "b", "y");
        assert!(dir.join("recorder-2027-01-01.log").exists());
        assert!(dir.join("recorder-2027-01-02.log").exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn old_files_are_pruned_and_other_files_stay() {
        let dir = tmp("prune");
        fs::create_dir_all(&dir).unwrap();
        for day in ["2026-12-20", "2026-12-25", "2026-12-26", "2026-12-31", "2027-01-01"] {
            fs::write(dir.join(format!("recorder-{day}.log")), "x").unwrap();
        }
        fs::write(dir.join("notes.txt"), "keep me").unwrap();
        fs::write(dir.join("recorder-odd.log"), "keep me too").unwrap();
        prune(&dir, &t(2027, 1, 1, 9, 0, 0), 7);
        let mut left: Vec<String> = fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        left.sort();
        // 2026-12-25 is 7 days before 2027-01-01: gone. 2026-12-26 is 6 days before: kept.
        assert_eq!(left, vec!["notes.txt", "recorder-2026-12-26.log", "recorder-2026-12-31.log", "recorder-2027-01-01.log", "recorder-odd.log"]);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_day_stops_growing_at_the_cap() {
        let dir = tmp("cap");
        let log = Logger::open(&dir, &t(2027, 1, 1, 0, 0, 0)).unwrap();
        let file = log.file_for(&t(2027, 1, 1, 0, 0, 0));
        fs::write(&file, vec![b'x'; (MAX_DAY_BYTES - 10) as usize]).unwrap();
        log.write_at(&t(2027, 1, 1, 1, 0, 0), "a", "this line tips it over");
        let len = fs::metadata(&file).unwrap().len();
        log.write_at(&t(2027, 1, 1, 1, 0, 1), "a", "dropped");
        assert_eq!(fs::metadata(&file).unwrap().len(), len, "nothing is added after the cap");
        assert!(fs::read_to_string(&file).unwrap().contains("log is full"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn civil_dates_and_unix_time_agree() {
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(days_from_civil(2027, 1, 1) - days_from_civil(2026, 12, 25), 7);
        let x = utc_from_unix_ms(1_798_761_600_000 + 4 * 3_600_000 + 25 * 60_000 + 7_123);
        assert_eq!((x.year, x.month, x.day, x.hour, x.minute, x.second, x.milli), (2027, 1, 1, 4, 25, 7, 123));
        assert_eq!(x.stamp(), "2027-01-01 04:25:07.123");
        assert_eq!(x.clock(), "04:25");
    }
}
