//! "All day": one recording made of parts. Each part is a normal take (`Session` with
//! `all_day: true`, its own folder, clock and crash marker); every `part_secs` the runner stops the
//! part and starts the next one (the gap is the warm-up, under a second). A closed part gets its
//! voice and computer sound squeezed to Opus on a background thread (`crate::squeeze`).
//!
//! While the front window hits a never-record rule (`crate::privacy`) the part pauses by itself and
//! resumes when that window leaves the front, unless the person paused by hand. The runner stops
//! with `SessionEvent::Failed(DISK_LOW)` when the disk runs low.
//!
//! A part that cannot start (screen locked or off, laptop just woke, mic asleep) is tried again
//! for as long as it takes (`allday::HandOver`: 1, 2, 5, 10 s, then every 30 s); only the disk
//! running low and the person's Stop end the day. A `Failed` from a part is a reason to roll to a
//! new part, never to end the day. Windows is asked to stay awake while the runner lives, and a
//! jump of the wall clock (the laptop slept) closes the old piece and starts a new one. Everything
//! that happens is written to the log (`crate::log`).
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
use crate::allday::{part_due, slept_for, HandOver, HandOverNote, DISK_LOW};
use crate::log;
use crate::power::{KeepAwake, SystemPower};
use crate::privacy::{blocked_by, NeverRecord};
use crate::squeeze::SqueezeQueue;
use crate::CaptureError;

const TICK: Duration = Duration::from_millis(250);
const DISK_EVERY: Duration = Duration::from_secs(30);

fn wall_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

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
    /// Every part folder that is saved (its `project.json` exists), oldest first. A part whose
    /// stop failed and could not be recovered is in `broken`, never here.
    pub parts: Vec<PathBuf>,
    /// Parts that could not be finished or recovered; their folders stay for a later recover.
    pub broken: Vec<PathBuf>,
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
    broken: Mutex<Vec<PathBuf>>,
    squeezers: Mutex<Vec<JoinHandle<()>>>,
    /// Parts whose voice squeeze failed; tried again at every roll and at stop.
    queue: Arc<Mutex<SqueezeQueue>>,
    /// The last `Failed` a running part sent. A part that fails is replaced, it does not end the day.
    part_failure: Mutex<Option<String>>,
    disk_low_sent: AtomicBool,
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

    /// The events of a part go to the app, except `Failed`: that is kept here (the runner starts
    /// a new part) and reaches the bar as a plain warning. Everything is logged.
    fn part_events(self: &Arc<Self>) -> Box<dyn Fn(SessionEvent) + Send + Sync> {
        let me = Arc::downgrade(self);
        let fwd = self.on_event.clone();
        Box::new(move |e| match e {
            SessionEvent::Failed(m) => {
                log::event("part failed", &m);
                if let Some(me) = me.upgrade() {
                    *lock(&me.part_failure) = Some(m.clone());
                }
                fwd(SessionEvent::Warning(m));
            }
            SessionEvent::Warning(w) => {
                log::event("warning", &w);
                fwd(SessionEvent::Warning(w));
            }
            other => fwd(other),
        })
    }

    fn start_part(self: &Arc<Self>) -> Result<Session, CaptureError> {
        let s = Session::start(self.session_opts(), self.part_events())?;
        if self.manual_pause.load(Ordering::SeqCst) || lock(&self.auto_by).is_some() {
            s.pause();
        }
        if self.muted.load(Ordering::SeqCst) {
            s.set_mic_muted(true);
        }
        Ok(s)
    }

    /// Close a part: count its time, keep its folder, squeeze its audio on a thread. A part whose
    /// stop failed is recovered from its crash marker; only a part that has a `project.json`
    /// afterwards counts as saved.
    fn close_part(&self, s: Session, squeeze_now: bool) -> Result<StopReport, CaptureError> {
        let dir = s.dir().to_path_buf();
        let r = s.stop();
        let mut squeeze_it = false;
        match &r {
            Ok(rep) => {
                lock(&self.parts).push(dir.clone());
                self.done_us.fetch_add(rep.duration_us, Ordering::SeqCst);
                log::event("part closed", &format!("{} ({:.0} s)", dir.display(), rep.duration_us as f64 / 1e6));
                squeeze_it = true;
            }
            Err(e) => {
                log::event("part stop failed", &format!("{}: {e}", dir.display()));
                let recovered = crate::ffmpeg::find_ffprobe().ok().and_then(|fp| crate::recover::recover_own(&dir, &fp).ok());
                match recovered {
                    Some(rep) => {
                        lock(&self.parts).push(dir.clone());
                        self.done_us.fetch_add(rep.duration_us, Ordering::SeqCst);
                        log::event("part recovered", &format!("{} ({:.0} s)", dir.display(), rep.duration_us as f64 / 1e6));
                        if rep.mic_squeezed == Some(false) {
                            lock(&self.queue).add(dir.clone());
                        }
                    }
                    None => {
                        log::event("part lost", &format!("{} could not be finished or recovered; the folder is kept", dir.display()));
                        lock(&self.broken).push(dir.clone());
                    }
                }
            }
        }
        if squeeze_it {
            let queue = self.queue.clone();
            let squeeze = move || {
                let ok = match (crate::ffmpeg::find_ffmpeg(), crate::ffmpeg::find_ffprobe()) {
                    (Ok(ff), Ok(fp)) => crate::squeeze::squeeze_all(&dir, &ff, &fp),
                    _ => false,
                };
                if !ok {
                    log::event("squeeze failed", &format!("{}: will be tried again", dir.display()));
                    lock(&queue).add(dir);
                }
            };
            if squeeze_now {
                squeeze();
            } else if let Ok(h) = thread::Builder::new().name("marz-squeeze".into()).spawn(squeeze) {
                lock(&self.squeezers).push(h);
            }
        }
        r
    }

    /// Try the parts whose squeeze failed once more (blocking). True when none is left waiting.
    fn retry_squeezes(&self) -> bool {
        let dirs = lock(&self.queue).take_all();
        if dirs.is_empty() {
            return true;
        }
        let tools = crate::ffmpeg::find_ffmpeg().ok().zip(crate::ffmpeg::find_ffprobe().ok());
        for d in dirs {
            let ok = tools.as_ref().is_some_and(|(ff, fp)| crate::squeeze::squeeze_all(&d, ff, fp));
            let mut q = lock(&self.queue);
            if ok {
                q.recovered += 1;
                log::event("squeeze recovered", &d.display().to_string());
            } else {
                q.add(d);
            }
        }
        lock(&self.queue).pending().is_empty()
    }

    fn with_current<R>(&self, f: impl FnOnce(&Session) -> R) -> Option<R> {
        lock(&self.current).as_ref().map(f)
    }

    /// Pause or resume for the never-record rules.
    fn apply_rule(&self, hit: Option<String>) {
        let mut auto = lock(&self.auto_by);
        match (hit, auto.is_some()) {
            (Some(rule), false) => {
                log::event("auto pause", &format!("never-record rule: {rule}"));
                *auto = Some(rule);
                drop(auto);
                self.with_current(Session::pause);
            }
            (Some(rule), true) => *auto = Some(rule),
            (None, true) => {
                log::event("auto resume", "the never-record window left the front");
                *auto = None;
                drop(auto);
                if !self.manual_pause.load(Ordering::SeqCst) {
                    self.with_current(Session::resume);
                }
            }
            (None, false) => {}
        }
    }

    fn run(self: &Arc<Self>) {
        // `SetThreadExecutionState` belongs to this thread: it holds for as long as the runner lives.
        let mut awake = KeepAwake::hold(SystemPower);
        log::event("all day", if awake.held() { "keeping Windows awake while recording" } else { "Windows refused the stay-awake request" });
        let clock0 = Instant::now();
        let mut part_started = Instant::now();
        let mut last_disk = Instant::now() - DISK_EVERY;
        let mut handover = HandOver::default();
        while !self.stop.load(Ordering::SeqCst) {
            // Only the sleep itself is measured: a roll that takes a while is not a sleeping laptop.
            let before = wall_ms();
            thread::sleep(TICK);
            if self.stop.load(Ordering::SeqCst) {
                break;
            }
            let slept = slept_for(before, wall_ms(), TICK.as_millis() as i64);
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
                    log::event("disk low", DISK_LOW);
                    (self.on_event)(SessionEvent::Failed(DISK_LOW.into()));
                }
            }

            // Why the running part must be replaced now (besides its age).
            let missing = lock(&self.current).is_none();
            let mut replace_because: Option<String> = None;
            if let Some(secs) = slept {
                log::event("resume", &format!("the laptop was asleep for about {secs} s"));
                awake.renew();
                if !missing {
                    replace_because = Some("the laptop woke up; the old piece is closed and a new one starts".into());
                }
            }
            if !missing && let Some(m) = lock(&self.part_failure).take() {
                replace_because.get_or_insert(format!("the running piece failed ({m}); starting a new one"));
            }
            if !missing && replace_because.is_none() && !part_due(part_started.elapsed().as_secs_f64(), self.opts.part_secs) {
                continue;
            }
            let now_s = clock0.elapsed().as_secs_f64();
            if missing && !handover.may_try(now_s) {
                continue; // waiting between tries
            }
            // Roll: take the part out, close it, start the next one, put it in.
            let roll = Instant::now();
            let old = lock(&self.current).take();
            if let Some(old) = old {
                if let Some(why) = &replace_because {
                    log::event("roll", why);
                }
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
                    *lock(&self.part_failure) = None;
                    let now_s = clock0.elapsed().as_secs_f64();
                    let dir = self.with_current(|s| s.dir().display().to_string()).unwrap_or_default();
                    log::event("roll", &format!("part closed in {closed_ms} ms, next started {} ms after: {dir}", roll.elapsed().as_millis() - closed_ms));
                    for note in handover.started(now_s) {
                        if let HandOverNote::Back { gap_secs } = note {
                            let text = format!("Recording again after a gap of {gap_secs:.0} s.");
                            log::event("gap", &text);
                            (self.on_event)(SessionEvent::Warning(text));
                        }
                    }
                    // A voice squeeze that failed earlier gets another go now that a fresh part runs.
                    if !lock(&self.queue).pending().is_empty() {
                        let me = self.clone();
                        let _ = thread::Builder::new().name("marz-squeeze-retry".into()).spawn(move || {
                            me.retry_squeezes();
                        });
                    }
                }
                Err(e) => {
                    *lock(&self.part_failure) = None; // that was this start, not a running part
                    let now_s = clock0.elapsed().as_secs_f64();
                    let notes = handover.failed(now_s, &e.to_string());
                    log::event("start failed", &format!("try {}: {e}; again in {} s", handover.failures(), crate::allday::retry_delay_secs(handover.failures())));
                    for note in notes {
                        let text = match note {
                            HandOverNote::Lost { error, retry_secs } => format!("The next piece did not start ({error}). Trying again in {retry_secs} s, for as long as it takes."),
                            HandOverNote::StillLost { tries, error } => format!("Still not recording after {tries} tries ({error}). Trying again every 30 s."),
                            HandOverNote::Back { .. } => continue,
                        };
                        (self.on_event)(SessionEvent::Warning(text));
                    }
                }
            }
        }
        log::event("all day", "runner ended");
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
            broken: Mutex::new(Vec::new()),
            squeezers: Mutex::new(Vec::new()),
            queue: Arc::new(Mutex::new(SqueezeQueue::default())),
            part_failure: Mutex::new(None),
            disk_low_sent: AtomicBool::new(false),
        });
        if free_bytes(&inner.opts.base.out_dir).is_some_and(|b| b < inner.opts.min_free_bytes) {
            return Err(CaptureError::User(DISK_LOW.replace(" All day recording stopped; every part so far is saved.", " Free some space first.")));
        }
        log::event("all day", &format!("start: parts of {} s in {}", inner.opts.part_secs, inner.opts.base.out_dir.display()));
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
        log::event("pause", "by hand");
        self.inner.manual_pause.store(true, Ordering::SeqCst);
        self.inner.with_current(Session::pause);
    }

    /// Resume by hand; stays paused while a never-record window is in front.
    pub fn resume(&self) {
        log::event("resume", "by hand");
        self.inner.manual_pause.store(false, Ordering::SeqCst);
        if self.auto_paused_by().is_none() {
            self.inner.with_current(Session::resume);
        }
    }

    pub fn set_mic_muted(&self, muted: bool) {
        log::event(if muted { "mute" } else { "unmute" }, "mic");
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

    /// Stop: close the running part, wait for every audio squeeze (and try the failed ones once
    /// more), list the parts that are saved and the ones that are not.
    pub fn stop(mut self) -> Result<AllDayReport, CaptureError> {
        log::event("stop", "asked to stop");
        self.inner.stop.store(true, Ordering::SeqCst);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
        let last = lock(&self.inner.current).take().map(|s| self.inner.close_part(s, true));
        let hs: Vec<_> = lock(&self.inner.squeezers).drain(..).collect();
        for h in hs {
            let _ = h.join();
        }
        self.inner.retry_squeezes();
        let not_squeezed = lock(&self.inner.queue).pending().to_vec();
        let parts = lock(&self.inner.parts).clone();
        let broken = lock(&self.inner.broken).clone();
        log::event("stop", &format!("{} parts saved, {} not finished, {} voice squeezes waiting", parts.len(), broken.len(), not_squeezed.len()));
        let last = match last {
            Some(Err(e)) if parts.is_empty() => return Err(e),
            Some(r) => r.ok(),
            None => None,
        };
        Ok(AllDayReport { parts, broken, last, not_squeezed })
    }
}
