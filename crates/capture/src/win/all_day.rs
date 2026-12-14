//! "All day": one recording made of parts. Each part is a normal take (`Session` with
//! `all_day: true`, its own folder, clock and crash marker); every `part_secs` the runner stops the
//! part and starts the next one (the gap is the warm-up, under a second). A closed part gets its
//! voice and computer sound squeezed to Opus on a background thread (`crate::squeeze`).
//!
//! While the front window hits a never-record rule (`crate::privacy`) the part pauses by itself and
//! resumes when that window leaves the front, unless the person paused by hand. The runner stops
//! with `SessionEvent::Failed(DISK_LOW)` when the disk runs low.
//!
//! Lock order: `current` alone. Rolling takes the part out of `current`, stops and starts outside
//! the lock, then puts the new part in, so the app's 250 ms state reads never wait for a roll.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use super::foreground::{free_bytes, front_window};
use super::session::{Progress, RecordOptions, Session, SessionEvent, StopReport};
use crate::allday::{part_due, DISK_LOW};
use crate::privacy::{blocked_by, NeverRecord};
use crate::CaptureError;

const TICK: Duration = Duration::from_millis(250);
const DISK_EVERY: Duration = Duration::from_secs(30);
/// A part that cannot start is tried again this many times (one tick apart) before the runner gives up.
const START_TRIES: u32 = 3;

type OnEvent = Arc<dyn Fn(SessionEvent) + Send + Sync>;
type NameFn = Arc<dyn Fn(&Path) -> String + Send + Sync>;

/// What to record. `base.name` is ignored: `part_name(out_dir)` names every part.
#[derive(Clone)]
pub struct AllDayOptions {
    pub base: RecordOptions,
    pub part_secs: u64,
    pub rules: NeverRecord,
    pub min_free_bytes: u64,
    pub part_name: NameFn,
    /// Tests only: read the front window from this file (`<exe>\t<title>`, empty: none) instead of
    /// Windows, so the never-record rules can be checked without taking focus from the person.
    pub front_feed: Option<PathBuf>,
}

/// What `stop` hands back.
#[derive(Debug)]
pub struct AllDayReport {
    /// Every part folder, oldest first.
    pub parts: Vec<PathBuf>,
    /// The last part's own report (None when it could not be finished).
    pub last: Option<StopReport>,
    /// Parts whose voice or computer sound stayed WAV (the squeeze failed; they still play).
    pub not_squeezed: Vec<PathBuf>,
}

struct Inner {
    opts: AllDayOptions,
    on_event: OnEvent,
    current: Mutex<Option<Session>>,
    stop: AtomicBool,
    manual_pause: AtomicBool,
    muted: AtomicBool,
    cursor_hidden: AtomicBool,
    auto_by: Mutex<Option<String>>,
    /// Recording time of the parts already closed.
    done_us: AtomicI64,
    parts: Mutex<Vec<PathBuf>>,
    squeezers: Mutex<Vec<JoinHandle<Option<PathBuf>>>>,
    disk_low_sent: AtomicBool,
}

/// `MARZ_ALLDAY_LOG` set: print how long each hand-over took (stderr).
fn debug_log() -> bool {
    std::env::var_os("MARZ_ALLDAY_LOG").is_some()
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// A running "All day" recording. Call `stop` to finish it.
pub struct AllDay {
    inner: Arc<Inner>,
    thread: Option<JoinHandle<()>>,
}

impl Inner {
    fn session_opts(&self) -> RecordOptions {
        let mut o = self.opts.base.clone();
        o.all_day = true;
        o.name = (self.opts.part_name)(&o.out_dir);
        o.cursor_hidden = self.cursor_hidden.load(Ordering::SeqCst);
        o
    }

    fn start_part(&self) -> Result<Session, CaptureError> {
        let fwd = self.on_event.clone();
        let s = Session::start(self.session_opts(), Box::new(move |e| fwd(e)))?;
        if self.manual_pause.load(Ordering::SeqCst) || lock(&self.auto_by).is_some() {
            s.pause();
        }
        if self.muted.load(Ordering::SeqCst) {
            s.set_mic_muted(true);
        }
        Ok(s)
    }

    /// Close a part: count its time, keep its folder, squeeze its audio on a thread.
    fn close_part(&self, s: Session, squeeze_now: bool) -> Result<StopReport, CaptureError> {
        let dir = s.dir().to_path_buf();
        lock(&self.parts).push(dir.clone());
        let r = s.stop();
        if let Ok(rep) = &r {
            self.done_us.fetch_add(rep.duration_us, Ordering::SeqCst);
        }
        let squeeze = move || {
            let ok = match (crate::ffmpeg::find_ffmpeg(), crate::ffmpeg::find_ffprobe()) {
                (Ok(ff), Ok(fp)) => crate::squeeze::squeeze_all(&dir, &ff, &fp),
                _ => false,
            };
            (!ok).then_some(dir)
        };
        if squeeze_now {
            if let Some(d) = squeeze() {
                lock(&self.squeezers).push(thread::spawn(move || Some(d)));
            }
        } else if let Ok(h) = thread::Builder::new().name("marz-squeeze".into()).spawn(squeeze) {
            lock(&self.squeezers).push(h);
        }
        r
    }

    fn with_current<R>(&self, f: impl FnOnce(&Session) -> R) -> Option<R> {
        lock(&self.current).as_ref().map(f)
    }

    /// Pause or resume for the never-record rules.
    fn apply_rule(&self, hit: Option<String>) {
        let mut auto = lock(&self.auto_by);
        match (hit, auto.is_some()) {
            (Some(rule), false) => {
                *auto = Some(rule);
                drop(auto);
                self.with_current(Session::pause);
            }
            (Some(rule), true) => *auto = Some(rule),
            (None, true) => {
                *auto = None;
                drop(auto);
                if !self.manual_pause.load(Ordering::SeqCst) {
                    self.with_current(Session::resume);
                }
            }
            (None, false) => {}
        }
    }

    fn run(&self) {
        let mut part_started = Instant::now();
        let mut last_disk = Instant::now() - DISK_EVERY;
        let mut start_fails = 0u32;
        while !self.stop.load(Ordering::SeqCst) {
            thread::sleep(TICK);
            if self.stop.load(Ordering::SeqCst) {
                break;
            }
            let hit = match &self.opts.front_feed {
                Some(f) => std::fs::read_to_string(f).ok().and_then(|t| {
                    let (exe, title) = t.trim_end_matches(['\r', '\n']).split_once('\t')?;
                    blocked_by(&self.opts.rules, exe, title)
                }),
                None => front_window().filter(|w| !w.own).and_then(|w| blocked_by(&self.opts.rules, &w.exe, &w.title)),
            };
            self.apply_rule(hit);

            if last_disk.elapsed() >= DISK_EVERY {
                last_disk = Instant::now();
                let low = free_bytes(&self.opts.base.out_dir).is_some_and(|b| b < self.opts.min_free_bytes);
                if low && !self.disk_low_sent.swap(true, Ordering::SeqCst) {
                    (self.on_event)(SessionEvent::Failed(DISK_LOW.into()));
                }
            }

            let missing = lock(&self.current).is_none();
            if !missing && !part_due(part_started.elapsed().as_secs_f64(), self.opts.part_secs) {
                continue;
            }
            // Roll: take the part out, close it, start the next one, put it in.
            let roll = Instant::now();
            let old = lock(&self.current).take();
            if let Some(old) = old {
                let _ = self.close_part(old, false);
            }
            let closed_ms = roll.elapsed().as_millis();
            if self.stop.load(Ordering::SeqCst) {
                break;
            }
            match self.start_part() {
                Ok(s) => {
                    *lock(&self.current) = Some(s);
                    part_started = Instant::now();
                    start_fails = 0;
                    if debug_log() {
                        eprintln!("[all day] part closed in {closed_ms} ms, next started {} ms after", roll.elapsed().as_millis() - closed_ms);
                    }
                }
                Err(e) => {
                    if debug_log() {
                        eprintln!("[all day] next part did not start: {e}");
                    }
                    start_fails += 1;
                    if start_fails >= START_TRIES {
                        (self.on_event)(SessionEvent::Failed(format!("The next All day part did not start: {e}")));
                        start_fails = 0;
                    }
                }
            }
        }
    }
}

impl AllDay {
    /// Start the first part. Returns once it records (as `Session::start`).
    pub fn start(opts: AllDayOptions, on_event: Box<dyn Fn(SessionEvent) + Send + Sync>) -> Result<AllDay, CaptureError> {
        let cursor_hidden = opts.base.cursor_hidden;
        let inner = Arc::new(Inner {
            opts,
            on_event: Arc::from(on_event),
            current: Mutex::new(None),
            stop: AtomicBool::new(false),
            manual_pause: AtomicBool::new(false),
            muted: AtomicBool::new(false),
            cursor_hidden: AtomicBool::new(cursor_hidden),
            auto_by: Mutex::new(None),
            done_us: AtomicI64::new(0),
            parts: Mutex::new(Vec::new()),
            squeezers: Mutex::new(Vec::new()),
            disk_low_sent: AtomicBool::new(false),
        });
        if free_bytes(&inner.opts.base.out_dir).is_some_and(|b| b < inner.opts.min_free_bytes) {
            return Err(CaptureError::User(DISK_LOW.replace(" All day recording stopped; every part so far is saved.", " Free some space first.")));
        }
        let first = inner.start_part()?;
        *lock(&inner.current) = Some(first);
        let run = inner.clone();
        let thread = thread::Builder::new().name("marz-all-day".into()).spawn(move || run.run());
        let thread = match thread {
            Ok(t) => t,
            Err(e) => {
                if let Some(s) = lock(&inner.current).take() {
                    let _ = inner.close_part(s, true);
                }
                return Err(e.into());
            }
        };
        Ok(AllDay { inner, thread: Some(thread) })
    }

    /// The part recording now (None during a roll).
    pub fn dir(&self) -> Option<PathBuf> {
        self.inner.with_current(|s| s.dir().to_path_buf())
    }

    /// Every part folder so far, the running one last.
    pub fn parts(&self) -> Vec<PathBuf> {
        let mut v = lock(&self.inner.parts).clone();
        v.extend(self.dir());
        v
    }

    /// The never-record rule that paused it now, if any.
    pub fn auto_paused_by(&self) -> Option<String> {
        lock(&self.inner.auto_by).clone()
    }

    /// Recording time of every part (pauses excluded), paused flag and the running part's counters.
    pub fn progress(&self) -> Progress {
        let mut p = self.inner.with_current(Session::progress).unwrap_or_default();
        p.rec_us += self.inner.done_us.load(Ordering::SeqCst);
        p.paused = self.is_paused();
        p
    }

    /// Paused by hand or by a never-record rule.
    pub fn is_paused(&self) -> bool {
        self.inner.manual_pause.load(Ordering::SeqCst) || self.auto_paused_by().is_some()
    }

    /// Pause by hand (kept across parts and over the never-record rules).
    pub fn pause(&self) {
        self.inner.manual_pause.store(true, Ordering::SeqCst);
        self.inner.with_current(Session::pause);
    }

    /// Resume by hand; stays paused while a never-record window is in front.
    pub fn resume(&self) {
        self.inner.manual_pause.store(false, Ordering::SeqCst);
        if self.auto_paused_by().is_none() {
            self.inner.with_current(Session::resume);
        }
    }

    pub fn set_mic_muted(&self, muted: bool) {
        self.inner.muted.store(muted, Ordering::SeqCst);
        self.inner.with_current(|s| s.set_mic_muted(muted));
    }

    pub fn is_mic_muted(&self) -> bool {
        self.inner.muted.load(Ordering::SeqCst)
    }

    /// Live hide cursor: logged in the running part and carried to the next parts.
    pub fn cursor_hidden(&self, hidden: bool) {
        self.inner.cursor_hidden.store(hidden, Ordering::SeqCst);
        self.inner.with_current(|s| s.cursor_hidden(hidden));
    }

    /// Run `f` on the running part (zooms, layouts, drawings are logged there). None during a roll.
    pub fn with_part<R>(&self, f: impl FnOnce(&Session) -> R) -> Option<R> {
        self.inner.with_current(f)
    }

    /// Stop: close the running part, wait for every audio squeeze, list the parts.
    pub fn stop(mut self) -> Result<AllDayReport, CaptureError> {
        self.inner.stop.store(true, Ordering::SeqCst);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
        let last = lock(&self.inner.current).take().map(|s| self.inner.close_part(s, true));
        let hs: Vec<_> = lock(&self.inner.squeezers).drain(..).collect();
        let not_squeezed = hs.into_iter().filter_map(|h| h.join().ok().flatten()).collect();
        let parts = lock(&self.inner.parts).clone();
        let last = match last {
            Some(Err(e)) if parts.len() <= 1 => return Err(e),
            Some(r) => r.ok(),
            None => None,
        };
        Ok(AllDayReport { parts, last, not_squeezed })
    }
}
