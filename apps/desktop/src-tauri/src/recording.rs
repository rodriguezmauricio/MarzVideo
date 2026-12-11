//! The running recording: one `Session` in app state, the recorder hotkeys, and stop into the editor.
//!
//! Hotkeys are registered while the recorder is open: during setup by a setup input thread (its
//! clock is never set, so it logs nothing), during the recording by the session's own input thread.
//! Both send `Hotkey`s on one channel to the `marz-hotkeys` thread, which calls the same functions
//! as the bar's buttons, so the keys work while another app has focus. Rust emits
//! `recorder://state` after every change and every 250 ms while recording. The bar and the overlay
//! switch to the recording look only on a state with `recording: true`, which is first emitted
//! after `Session::start` returned, that is after `SessionEvent::Recording` (the warm-up rule).

use crate::recorder::Rect;
use marz_capture::project::{NormRect, ZoomPreset};
use serde::{Deserialize, Serialize};
use std::sync::{Arc, atomic::{AtomicBool, Ordering}};

pub const STATE_EVENT: &str = "recorder://state";
pub const WARNING_EVENT: &str = "recorder://warning";
pub const FAILED_EVENT: &str = "recorder://failed";
/// Sent to the main window with the project folder after a stop.
pub const OPEN_EVENT: &str = "recorder://open-project";

pub const NOT_RECORDING: &str = "Nothing is recording.";
pub const PRESET_INVALID: &str = "A zoom preset is not valid. Draw it again.";

#[derive(Deserialize, Debug, Clone, PartialEq)]
pub struct PresetDto {
    pub id: String,
    pub name: String,
    pub rect: NormRect,
}

/// What the bar sends on Record (built from the setup by `recordOptions` in the page).
#[derive(Deserialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RecordOptionsDto {
    /// "full", "region" or "exact".
    pub mode: String,
    /// Physical pixels relative to the monitor (ignored in Full screen).
    pub region: Rect,
    /// None records without a mic.
    pub mic_id: Option<String>,
    /// Also record the computer's sound (`system.wav`). Missing from older pages: off.
    #[serde(default)]
    pub system_audio: bool,
    /// Media Foundation camera id; None (and older pages) record without a camera.
    #[serde(default)]
    pub camera_id: Option<String>,
    pub cursor_hidden: bool,
    /// Log shortcuts and named keys into `events.jsonl` (`key` lines). Missing from older pages: off.
    #[serde(default)]
    pub log_keys: bool,
    /// Ids "p1" to "p9", rects normalized to the region (the monitor in Full screen).
    pub presets: Vec<PresetDto>,
    /// The AI checklist topics, one per entry. Missing from older pages: none.
    #[serde(default)]
    pub checklist: Vec<String>,
    /// "All day": 720p at 10 fps in 30 minute parts, voice squeezed to Opus, never-record pauses.
    /// No camera, computer sound, key log or checklist then. Missing from older pages: off.
    #[serde(default)]
    pub all_day: bool,
    /// "Start hidden": the recording starts with every recorder visual hidden (Hide all). Screen
    /// only. Missing from older pages: off.
    #[serde(default)]
    pub hide_all: bool,
}

/// The checked options.
#[derive(Debug, Clone, PartialEq)]
pub struct Plan {
    pub region: Option<Rect>,
    pub mic_id: Option<String>,
    pub system_audio: bool,
    pub camera_id: Option<String>,
    pub cursor_hidden: bool,
    pub log_keys: bool,
    pub presets: Vec<ZoomPreset>,
    pub checklist: Vec<marz_capture::events::ChecklistTopic>,
    pub all_day: bool,
    pub hide_all: bool,
}

/// The session preset id for hotkey Ctrl+n.
pub fn preset_id(n: u8) -> String {
    format!("p{n}")
}

fn valid_rect(r: &NormRect) -> bool {
    const E: f64 = 1e-9;
    [r.x, r.y, r.w, r.h].iter().all(|v| v.is_finite())
        && r.x >= -E
        && r.y >= -E
        && r.w > 0.0
        && r.h > 0.0
        && r.x + r.w <= 1.0 + E
        && r.y + r.h <= 1.0 + E
}

/// Check the page's options: a known mode, presets "p1" to "p9" once each with a rect inside the
/// source. Presets come back in id order; an empty name becomes "Zoom n".
pub fn plan(dto: RecordOptionsDto) -> Result<Plan, String> {
    let region = match dto.mode.as_str() {
        "full" => None,
        "region" | "exact" => Some(dto.region),
        _ => return Err("Pick a capture mode.".into()),
    };
    let mut presets: Vec<ZoomPreset> = Vec::new();
    for p in dto.presets {
        let n = p.id.strip_prefix('p').filter(|n| n.len() == 1).and_then(|n| n.parse::<u8>().ok()).filter(|n| (1..=9).contains(n));
        let Some(n) = n else { return Err(PRESET_INVALID.into()) };
        if !valid_rect(&p.rect) || presets.iter().any(|q| q.id == p.id) {
            return Err(PRESET_INVALID.into());
        }
        let name = p.name.trim();
        let name = if name.is_empty() { format!("Zoom {n}") } else { name.to_string() };
        presets.push(ZoomPreset { id: p.id, name, rect: p.rect });
    }
    presets.sort_by(|a, b| a.id.cmp(&b.id));
    let checklist = crate::checklist::topics(&dto.checklist);
    let plan = Plan { region, mic_id: dto.mic_id, system_audio: dto.system_audio, camera_id: dto.camera_id, cursor_hidden: dto.cursor_hidden, log_keys: dto.log_keys, presets, checklist, all_day: dto.all_day, hide_all: dto.hide_all };
    Ok(if plan.all_day { Plan { system_audio: false, camera_id: None, log_keys: false, checklist: Vec::new(), ..plan } } else { plan })
}

/// Record more: the size part 1 was recorded at (`parts[0].source`, else `source`), from `project.json`.
pub fn first_part_size(project_json: &str) -> Option<(u32, u32)> {
    let v: serde_json::Value = serde_json::from_str(project_json).ok()?;
    let src = v["parts"].as_array().and_then(|a| a.first()).map_or(&v["source"], |p| &p["source"]);
    Some((src["width"].as_f64()? as u32, src["height"].as_f64()? as u32))
}

/// The sentence when a new part would not have part 1's size (events and drawings are in screen pixels).
pub fn size_mismatch(first: (u32, u32), now: (u32, u32)) -> Option<String> {
    (first != now).then(|| format!("Record more needs the same capture size as the first part ({} x {}). Pick that area and record again.", first.0, first.1))
}

/// `<stamp> Recording`, then `<stamp> Recording 2`, `3`, ... while `taken` says the name is used.
/// `stamp` is the local time as `YYYY-MM-DD HH.mm`.
pub fn recording_name(stamp: &str, taken: impl Fn(&str) -> bool) -> String {
    let base = format!("{stamp} Recording");
    if !taken(&base) {
        return base;
    }
    (2u32..).map(|n| format!("{base} {n}")).find(|n| !taken(n)).unwrap_or(base)
}

/// The active preset after a zoom request. Mirrors `Session::zoom`: ignored while paused, unknown
/// presets ignored, zoom out clears.
pub fn next_active(active: Option<&str>, request: Option<&str>, paused: bool, presets: &[String]) -> Option<String> {
    if paused {
        return active.map(str::to_string);
    }
    match request {
        Some(id) if presets.iter().any(|p| p == id) => Some(id.to_string()),
        Some(_) => active.map(str::to_string),
        None => None,
    }
}

/// What the bar and the overlay show while recording.
#[derive(Serialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RecState {
    pub recording: bool,
    pub paused: bool,
    pub muted: bool,
    /// The recording has a mic track (Mute works).
    pub mic: bool,
    /// Session preset id ("p1") of the live zoom, if any.
    pub active_preset: Option<String>,
    /// Recording time, pauses excluded.
    pub rec_us: i64,
    /// Draw mode is on: the overlay takes the mouse and the keyboard (Ctrl+Shift+D).
    pub drawing: bool,
    /// The cursor is hidden in the video from now on (live hide cursor, Ctrl+Shift+H). The real cursor stays.
    pub cursor_hidden: bool,
    /// The picture has the cursor in it, so it cannot be hidden. Always false today: the capture
    /// records without the cursor (`source.cursor` "layer").
    pub cursor_baked: bool,
    /// The AI checklist topics and their ticks (empty: no checklist).
    pub checklist: Vec<crate::checklist::CheckItem>,
    /// Why the topics cannot tick by listening ("No microphone"), or None.
    pub checklist_note: Option<String>,
    /// An "All day" recording (parts, voice squeezed, never-record pauses).
    pub all_day: bool,
    /// The never-record rule that paused it now ("bank", "1Password"), or None.
    pub paused_for: Option<String>,
    /// Hide all: every recorder visual is hidden on screen and the bar is one dot (Ctrl+Shift+A).
    /// Screen only: nothing is logged and the video does not change.
    pub ui_hidden: bool,
}

/// One live drawing change from the overlay. Points and width are physical pixels from the
/// monitor's top-left (the overlay's); `ago_us` is how long before now the stroke was pressed.
#[derive(Deserialize, Debug, Clone, PartialEq)]
#[serde(tag = "op", rename_all = "camelCase")]
pub enum DrawOpDto {
    #[serde(rename_all = "camelCase")]
    Add { id: String, ago_us: i64, stroke: marz_capture::events::DrawStroke },
    Remove { id: String },
    Clear,
}

/// Enter (true), leave (false) or toggle (None) draw mode while recording. Not while paused.
#[tauri::command]
pub fn toggle_draw(app: tauri::AppHandle, on: Option<bool>) -> Result<(), String> {
    imp::draw_mode(&app, on)
}

/// Hide (true), show (false) or toggle (None) the cursor in the video while recording. Logged as a
/// `cursorHidden` line; the real cursor and the capture do not change.
#[tauri::command]
pub fn toggle_cursor(app: tauri::AppHandle, hidden: Option<bool>) -> Result<(), String> {
    imp::hide_cursor(&app, hidden)
}

/// Hide (true), show (false) or toggle (None) every recorder visual while recording. Screen only.
#[tauri::command]
pub fn toggle_hide_all(app: tauri::AppHandle, hidden: Option<bool>) -> Result<(), String> {
    imp::hide_all(&app, hidden)
}

/// Log a live drawing change (only in draw mode; points are moved from monitor to screen pixels).
#[tauri::command]
pub fn draw_op(app: tauri::AppHandle, op: DrawOpDto) -> Result<(), String> {
    let mon = crate::recorder::current_monitor(&app)?;
    let op = match op {
        DrawOpDto::Add { id, ago_us, mut stroke } => {
            for p in &mut stroke.points {
                p[0] += f64::from(mon.x);
                p[1] += f64::from(mon.y);
            }
            DrawOpDto::Add { id, ago_us, stroke }
        }
        other => other,
    };
    imp::draw_op(&app, op)
}

/// Tick a checklist topic (`id` None: the next open one) while recording.
pub fn checklist_tick(app: &tauri::AppHandle, id: Option<&str>, at_us: Option<i64>, by: &str) -> Result<(), String> {
    imp::checklist_tick(app, id, at_us, by)
}

/// Sent to the main window when a stop could not finish the files (the recover banner has it).
pub const STOP_FAILED_EVENT: &str = "recorder://stop-failed";
pub const STOP_FAILED: &str = "Recording could not be finished. Recover it below.";

/// What closing the recorder did with the recording.
#[derive(Debug, Clone, PartialEq)]
pub enum Shutdown {
    /// Nothing was recording.
    Nothing,
    /// Another stop (or a failure) is finishing the recording; it shows the main window when done.
    Busy,
    /// The recording was stopped: its folder, or why the files could not be finished.
    Stopped(Result<String, String>),
    /// An "All day" recording was stopped: how many parts it saved. Home shows, no editor and no
    /// AI pass (a day of parts would spend his Claude quota on every one).
    AllDayStopped(Result<usize, String>),
}

/// Sent to the main window after an "All day" stop, with the sentence for Home.
pub const ALL_DAY_STOPPED_EVENT: &str = "recorder://all-day-stopped";

/// The Home sentence after an "All day" stop.
pub fn all_day_saved(parts: usize) -> String {
    match parts {
        1 => "All day saved: 1 part. Raw files stay on this laptop.".into(),
        n => format!("All day saved: {n} parts. Raw files stay on this laptop."),
    }
}

/// What the start, stop and failure paths share, all under one lock, so they cannot race: the
/// running recording, the attempt being started, a stop in progress, and a failure that came in
/// before its session was stored.
#[derive(Debug)]
pub struct Slot<T> {
    live: Option<T>,
    live_attempt: u64,
    starting: Option<u64>,
    stopping: bool,
    pending_fail: Option<(u64, String)>,
    mic_test: Option<Arc<AtomicBool>>,
}

impl<T> Default for Slot<T> {
    fn default() -> Self {
        Slot { live: None, live_attempt: 0, starting: None, stopping: false, pending_fail: None, mic_test: None }
    }
}

/// What to do with an engine failure.
#[derive(Debug, PartialEq)]
pub enum FailRoute<T> {
    /// It belongs to the running recording: the caller stops it (the slot is now stopping).
    Handle(T),
    /// Its session is still being stored: `attach` hands it back.
    Deferred,
    /// Old, already stopping, or a failed start (that returns its own error).
    Ignored,
}

/// What a stop finds.
#[derive(Debug, PartialEq)]
pub enum Take<T> {
    Nothing,
    Busy,
    Took(T),
}

impl<T> Slot<T> {
    pub fn live(&self) -> Option<&T> {
        self.live.as_ref()
    }

    pub fn live_mut(&mut self) -> Option<&mut T> {
        self.live.as_mut()
    }

    pub fn is_starting(&self) -> bool {
        self.starting.is_some()
    }

    fn setup_mic_idle(&self) -> bool {
        self.live.is_none() && self.starting.is_none() && !self.stopping && self.mic_test.is_none()
    }

    fn begin_mic_test(&mut self) -> Result<Arc<AtomicBool>, String> {
        if !self.setup_mic_idle() {
            return Err("The microphone is busy. Finish the current test or recording first.".into());
        }
        let cancel = Arc::new(AtomicBool::new(false));
        self.mic_test = Some(cancel.clone());
        Ok(cancel)
    }

    fn cancel_mic_test(&self) -> bool {
        self.mic_test.as_ref().is_some_and(|cancel| !cancel.swap(true, Ordering::AcqRel))
    }

    fn finish_mic_test(&mut self) {
        self.mic_test = None;
    }

    /// A start may begin: nothing running, starting or stopping.
    pub fn begin_start(&mut self, attempt: u64) -> Result<(), String> {
        if self.mic_test.is_some() {
            return Err("Finish or cancel the microphone test before recording.".into());
        }
        if self.starting.is_some() {
            return Err("The recording is starting.".into());
        }
        if self.live.is_some() || self.stopping {
            return Err("A recording is already running.".into());
        }
        self.starting = Some(attempt);
        self.pending_fail = None;
        Ok(())
    }

    /// The engine refused to start.
    pub fn start_failed(&mut self) {
        self.starting = None;
        self.pending_fail = None;
    }

    /// Store the started session. If its failure already came in, the session comes back with
    /// the sentence (and the slot is stopping), so the caller stops it at once.
    pub fn attach(&mut self, attempt: u64, live: T) -> Option<(T, String)> {
        self.starting = None;
        match self.pending_fail.take() {
            Some((a, msg)) if a == attempt => {
                self.stopping = true;
                Some((live, msg))
            }
            _ => {
                self.live = Some(live);
                self.live_attempt = attempt;
                None
            }
        }
    }

    pub fn fail(&mut self, attempt: u64, msg: String) -> FailRoute<T> {
        if !self.stopping && self.live_attempt == attempt && let Some(l) = self.live.take() {
            self.stopping = true;
            return FailRoute::Handle(l);
        }
        if self.starting == Some(attempt) {
            self.pending_fail = Some((attempt, msg));
            return FailRoute::Deferred;
        }
        FailRoute::Ignored
    }

    /// Take the recording to stop it; a second stop while one runs gets `Busy`.
    pub fn take_for_stop(&mut self) -> Take<T> {
        if self.stopping {
            return Take::Busy;
        }
        match self.live.take() {
            Some(l) => {
                self.stopping = true;
                Take::Took(l)
            }
            None => Take::Nothing,
        }
    }

    pub fn stop_done(&mut self) {
        self.stopping = false;
    }
}

pub use imp::{arm_setup_keys, set_append, set_open, shutdown, Recording};
pub(crate) use imp::{cancel_mic_test, setup_mic_idle};
#[cfg(windows)]
pub(crate) use imp::{begin_mic_test, finish_mic_test};

/// Start recording with the bar's setup. Returns once the engine reports Recording.
#[tauri::command(async)]
pub fn start_recording(app: tauri::AppHandle, opts: RecordOptionsDto) -> Result<(), String> {
    imp::start(&app, plan(opts)?)
}

#[tauri::command]
pub fn pause_recording(app: tauri::AppHandle) -> Result<(), String> {
    imp::pause(&app, Some(true))
}

#[tauri::command]
pub fn resume_recording(app: tauri::AppHandle) -> Result<(), String> {
    imp::pause(&app, Some(false))
}

#[tauri::command]
pub fn set_mic_muted(app: tauri::AppHandle, muted: bool) -> Result<(), String> {
    imp::mute(&app, Some(muted))
}

/// `Some("p1")` zooms into that preset, None zooms out.
#[tauri::command]
pub fn trigger_zoom(app: tauri::AppHandle, preset_id: Option<String>) -> Result<(), String> {
    imp::zoom(&app, preset_id)
}

/// Move or resize a zoom preset while recording (`preset_id` "p1"..; rect normalized to the
/// source). The zoom running on it now and later zooms to it take the new frame.
#[tauri::command]
pub fn set_preset_rect(app: tauri::AppHandle, preset_id: String, rect: NormRect) -> Result<(), String> {
    if !valid_rect(&rect) {
        return Err(PRESET_INVALID.into());
    }
    imp::set_preset_rect(&app, &preset_id, rect)
}

/// Stop, close the recorder, show the main window and open the project there. Returns the folder.
#[tauri::command(async)]
pub fn stop_recording(app: tauri::AppHandle) -> Result<String, String> {
    if !imp::is_live(&app) {
        return Err(NOT_RECORDING.into());
    }
    match crate::recorder::close_all(&app) {
        Shutdown::Stopped(r) => r,
        Shutdown::AllDayStopped(r) => r.map(all_day_saved),
        Shutdown::Busy => Err("The recording is already stopping.".into()),
        Shutdown::Nothing => Err(NOT_RECORDING.into()),
    }
}

#[tauri::command]
pub fn recording_state(app: tauri::AppHandle) -> RecState {
    imp::snapshot(&app)
}

#[cfg(windows)]
mod imp {
    use super::*;
    use crate::recorder::{BAR, OVERLAY};
    use marz_capture::region::PxRect;
    use marz_capture::events::LAYOUTS;
    use marz_capture::win::input::{self, Hotkey, InputHandle, InputShared};
    use marz_capture::win::new_clock;
    use marz_capture::win::all_day::{AllDay, AllDayOptions};
    use marz_capture::win::session::{Progress, RecordOptions, Session, SessionEvent};
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    use std::sync::{mpsc, Mutex, MutexGuard, OnceLock};
    use std::thread;
    use std::time::Duration;
    use tauri::{AppHandle, Emitter, Manager};

    const FPS: u32 = 60;
    const TICK: Duration = Duration::from_millis(250);

    /// A normal take, or an "All day" recording made of parts (calls go to the running part).
    enum Rec {
        Take(Box<Session>),
        AllDay(AllDay),
    }

    impl Rec {
        fn progress(&self) -> Progress {
            match self {
                Rec::Take(s) => s.progress(),
                Rec::AllDay(a) => a.progress(),
            }
        }
        fn is_paused(&self) -> bool {
            match self {
                Rec::Take(s) => s.is_paused(),
                Rec::AllDay(a) => a.is_paused(),
            }
        }
        fn pause(&self) {
            match self {
                Rec::Take(s) => s.pause(),
                Rec::AllDay(a) => a.pause(),
            }
        }
        fn resume(&self) {
            match self {
                Rec::Take(s) => s.resume(),
                Rec::AllDay(a) => a.resume(),
            }
        }
        fn is_mic_muted(&self) -> bool {
            match self {
                Rec::Take(s) => s.is_mic_muted(),
                Rec::AllDay(a) => a.is_mic_muted(),
            }
        }
        fn set_mic_muted(&self, m: bool) {
            match self {
                Rec::Take(s) => s.set_mic_muted(m),
                Rec::AllDay(a) => a.set_mic_muted(m),
            }
        }
        fn cursor_hidden(&self, h: bool) {
            match self {
                Rec::Take(s) => s.cursor_hidden(h),
                Rec::AllDay(a) => a.cursor_hidden(h),
            }
        }
        /// The never-record rule pausing an "All day" recording now.
        fn auto_paused_by(&self) -> Option<String> {
            match self {
                Rec::Take(_) => None,
                Rec::AllDay(a) => a.auto_paused_by(),
            }
        }
        /// Run `f` on the session that logs events now (the running part for "All day").
        fn with<R>(&self, f: impl FnOnce(&Session) -> R) -> Option<R> {
            match self {
                Rec::Take(s) => Some(f(s)),
                Rec::AllDay(a) => a.with_part(f),
            }
        }
        fn zoom(&self, id: Option<&str>) {
            self.with(|s| s.zoom(id));
        }
        fn layout(&self, name: &str) {
            self.with(|s| s.layout(name));
        }
        fn draw_add(&self, id: &str, ago_us: i64, stroke: &marz_capture::events::DrawStroke) {
            self.with(|s| s.draw_add(id, ago_us, stroke));
        }
        fn draw_remove(&self, id: &str) {
            self.with(|s| s.draw_remove(id));
        }
        fn draw_clear(&self) {
            self.with(Session::draw_clear);
        }
        fn set_preset_rect(&self, id: &str, rect: NormRect) {
            self.with(|s| s.set_preset_rect(id, rect));
        }
        fn checklist_list(&self, items: &[marz_capture::events::ChecklistTopic]) {
            self.with(|s| s.checklist_list(items));
        }
        fn checklist_tick(&self, id: &str, at_us: i64, by: &str) {
            self.with(|s| s.checklist_tick(id, at_us, by));
        }
        fn rec_us(&self) -> Option<i64> {
            self.with(Session::rec_us).flatten()
        }
        fn mic_first_rec_us(&self) -> Option<i64> {
            self.with(Session::mic_first_rec_us).flatten()
        }
        fn dir(&self) -> std::path::PathBuf {
            match self {
                Rec::Take(s) => s.dir().to_path_buf(),
                Rec::AllDay(a) => a.dir().unwrap_or_default(),
            }
        }
    }

    struct Live {
        session: Rec,
        presets: Vec<String>,
        active: Option<String>,
        mic: bool,
        /// The live camera layout (`events::LAYOUTS`), so a repeat press is not logged again.
        layout: &'static str,
        /// Draw mode is on.
        drawing: bool,
        /// Live hide cursor state (starts at the setup's Hide cursor toggle).
        cursor_hidden: bool,
        checklist: Vec<crate::checklist::CheckItem>,
        checklist_note: Option<String>,
        /// Hide all (starts at the setup's Start hidden switch).
        ui_hidden: bool,
        /// Record more: the project this part is added to (the stop lands there).
        append: Option<std::path::PathBuf>,
    }

    /// Lock order: `slot` alone, or `keys` alone; never both. Nothing that emits or touches a
    /// window runs under `slot`, and `Session::start` and `stop` run outside it.
    #[derive(Default)]
    pub struct Recording {
        slot: Mutex<Slot<Live>>,
        /// The setup hotkeys (an input thread without a clock) while the recorder is open and not recording.
        keys: Mutex<Option<InputHandle>>,
        hotkeys: OnceLock<mpsc::Sender<Hotkey>>,
        /// The recorder windows are open. `close_all` clears it before it frees the keys, so a
        /// start that fails after a close never registers them again.
        open: AtomicBool,
        attempts: AtomicU64,
        /// Bumped on every start and stop, so an old 250 ms ticker ends.
        generation: AtomicU64,
        /// Record more: the next recording is added to this project as a new part (set on every open).
        append: Mutex<Option<std::path::PathBuf>>,
    }

    /// Record more: where the next recording goes (None: a new project). Set each time the recorder opens.
    pub fn set_append(app: &AppHandle, dir: Option<std::path::PathBuf>) {
        *lock(&state(app).append) = dir;
    }

    fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
        m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn state(app: &AppHandle) -> tauri::State<'_, Recording> {
        app.state::<Recording>()
    }

    pub fn set_open(app: &AppHandle, open: bool) {
        state(app).open.store(open, Ordering::SeqCst);
    }

    fn is_open(app: &AppHandle) -> bool {
        state(app).open.load(Ordering::SeqCst)
    }

    pub fn setup_mic_idle(app: &AppHandle) -> bool {
        is_open(app) && lock(&state(app).slot).setup_mic_idle()
    }

    pub fn begin_mic_test(app: &AppHandle) -> Result<Arc<AtomicBool>, String> {
        let st = state(app);
        let mut slot = lock(&st.slot);
        if !st.open.load(Ordering::Acquire) {
            return Err("Open the recorder setup before testing the microphone.".into());
        }
        slot.begin_mic_test()
    }

    pub fn cancel_mic_test(app: &AppHandle) -> bool {
        lock(&state(app).slot).cancel_mic_test()
    }

    pub fn finish_mic_test(app: &AppHandle) {
        lock(&state(app).slot).finish_mic_test();
    }

    pub fn is_live(app: &AppHandle) -> bool {
        lock(&state(app).slot).live().is_some()
    }

    pub fn snapshot(app: &AppHandle) -> RecState {
        let st = state(app);
        let g = lock(&st.slot);
        let Some(l) = g.live() else { return RecState::default() };
        let p = l.session.progress();
        RecState {
            recording: true,
            paused: p.paused,
            muted: l.session.is_mic_muted(),
            mic: l.mic,
            active_preset: l.active.clone(),
            rec_us: p.rec_us,
            drawing: l.drawing,
            cursor_hidden: l.cursor_hidden,
            cursor_baked: false,
            checklist: l.checklist.clone(),
            checklist_note: l.checklist_note.clone(),
            all_day: matches!(l.session, Rec::AllDay(_)),
            paused_for: l.session.auto_paused_by(),
            ui_hidden: l.ui_hidden,
        }
    }

    /// Send the state to both recorder windows. False when nothing is recording.
    fn emit_state(app: &AppHandle) -> bool {
        let s = snapshot(app);
        for w in [BAR, OVERLAY] {
            let _ = app.emit_to(w, STATE_EVENT, &s);
        }
        s.recording
    }

    /// The channel every hotkey goes to; the first call starts the `marz-hotkeys` thread.
    fn hotkey_sender(app: &AppHandle) -> mpsc::Sender<Hotkey> {
        state(app)
            .hotkeys
            .get_or_init(|| {
                let (tx, rx) = mpsc::channel::<Hotkey>();
                let app = app.clone();
                // If the thread cannot start, the hotkeys do nothing; the buttons still work.
                let _ = thread::Builder::new().name("marz-hotkeys".into()).spawn(move || {
                    for h in rx {
                        on_hotkey(&app, h);
                    }
                });
                tx
            })
            .clone()
    }

    fn on_hotkey(app: &AppHandle, h: Hotkey) {
        match h {
            Hotkey::RecordStop => {
                let (live, starting) = {
                    let st = state(app);
                    let g = lock(&st.slot);
                    (g.live().is_some(), g.is_starting())
                };
                if live {
                    let _ = crate::recorder::close_all(app);
                } else if !starting && is_open(app) {
                    // The setup lives in the bar: it starts the recording with it.
                    let _ = app.emit_to(BAR, "recorder://record", ());
                }
            }
            Hotkey::Pause => {
                let _ = pause(app, None);
            }
            Hotkey::Mute => {
                let _ = mute(app, None);
            }
            Hotkey::Preset(n) => {
                let _ = zoom(app, Some(preset_id(n)));
            }
            Hotkey::ZoomOut => {
                let _ = zoom(app, None);
            }
            Hotkey::Layout(n) => {
                let _ = layout(app, n);
            }
            Hotkey::Draw => {
                let _ = draw_mode(app, None);
            }
            Hotkey::Check => {
                let _ = checklist_tick(app, None, None, "hand");
            }
            Hotkey::HideCursor => {
                let _ = hide_cursor(app, None);
            }
            Hotkey::HideAll => {
                let _ = hide_all(app, None);
            }
        }
    }

    /// Register the hotkeys for the setup, only while the recorder is open. Warnings ("Hotkey
    /// Ctrl+1 is taken by another app") go to the bar. `close_all` clears `open` before it takes
    /// the keys lock, so either this sees the close and does nothing, or the close frees what this
    /// registered; the re-check after starting is a second guard.
    pub fn arm_setup_keys(app: &AppHandle) {
        let st = state(app);
        let mut keys = lock(&st.keys);
        if keys.is_some() || !is_open(app) {
            return;
        }
        let (warn_tx, warn_rx) = mpsc::channel::<String>();
        let shared = InputShared::new(new_clock(), hotkey_sender(app), warn_tx);
        let Ok(h) = input::start(shared, true) else { return };
        if !is_open(app) {
            let _ = h.stop();
            return;
        }
        *keys = Some(h);
        let app = app.clone();
        // Ends when the input thread is stopped (its warning sender is dropped then).
        let _ = thread::Builder::new().name("marz-setup-warn".into()).spawn(move || {
            for w in warn_rx {
                let _ = app.emit_to(BAR, WARNING_EVENT, w);
            }
        });
    }

    fn disarm_setup_keys(app: &AppHandle) {
        let h = lock(&state(app).keys).take();
        if let Some(h) = h {
            let _ = h.stop(); // joins: the keys are free for the session afterwards
        }
    }

    fn local_stamp() -> String {
        let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
        format!("{:04}-{:02}-{:02} {:02}.{:02}", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute)
    }

    pub fn start(app: &AppHandle, plan: Plan) -> Result<(), String> {
        let st = state(app);
        let attempt = st.attempts.fetch_add(1, Ordering::SeqCst) + 1;
        lock(&st.slot).begin_start(attempt)?;
        let topics = plan.checklist.clone();
        let cursor_hidden = plan.cursor_hidden;
        let ui_hidden = plan.hide_all;
        let append = lock(&st.append).clone();
        let (session, presets, mic) = match open_session(app, attempt, plan, append.as_deref()) {
            Ok(s) => s,
            Err(e) => {
                lock(&st.slot).start_failed();
                arm_setup_keys(app); // only if the recorder is still open
                return Err(e);
            }
        };
        let generation = st.generation.fetch_add(1, Ordering::SeqCst) + 1;
        // The checklist: its `list` line now, and how its topics tick (listening, or by hand only).
        let listen = if topics.is_empty() {
            None
        } else {
            session.checklist_list(&topics);
            Some(checklist_listen(app, mic, &session.dir(), &topics))
        };
        if cfg!(debug_assertions) && let Some(Err(note)) = &listen {
            eprintln!("[checklist] not listening: {note}");
        }
        let checklist_note = match &listen {
            Some(Err(note)) => Some(note.to_string()),
            _ => None,
        };
        let checklist = crate::checklist::items_of(&topics);
        let early = lock(&st.slot).attach(attempt, Live { session, presets, active: None, mic, layout: LAYOUTS[0], drawing: false, cursor_hidden, checklist, checklist_note, ui_hidden, append });
        if let Some((live, msg)) = early {
            // The engine failed between its start and here: handle it as any failure.
            after_failure(app, live, msg);
            return Ok(());
        }
        if !is_open(app) {
            // The recorder was closed while starting: keep what was recorded and open it.
            let _ = crate::recorder::close_all(app);
            return Ok(());
        }
        emit_state(app);
        if let Some(Ok(setup)) = listen {
            let (a1, a2, a3) = (app.clone(), app.clone(), app.clone());
            let _ = thread::Builder::new().name("marz-checklist".into()).spawn(move || {
                let alive = move || state(&a1).generation.load(Ordering::SeqCst) == generation;
                let clock = move || {
                    let st = state(&a2);
                    let g = lock(&st.slot);
                    g.live().and_then(|l| l.session.rec_us().map(|t| (t, l.session.mic_first_rec_us())))
                };
                crate::checklist::live::run(a3, setup, alive, clock);
            });
        }
        let app = app.clone();
        let _ = thread::Builder::new().name("marz-rec-tick".into()).spawn(move || {
            loop {
                thread::sleep(TICK);
                if state(&app).generation.load(Ordering::SeqCst) != generation || !emit_state(&app) {
                    break;
                }
            }
        });
        Ok(())
    }

    /// How the checklist listens: the live setup, or why it cannot (the overlay's note).
    /// `MARZ_CHECKLIST_FEED` (a 16-bit mono WAV) replaces the mic, for checks without speaking.
    fn checklist_listen(
        app: &AppHandle,
        mic: bool,
        dir: &std::path::Path,
        topics: &[marz_capture::events::ChecklistTopic],
    ) -> Result<crate::checklist::live::Setup, &'static str> {
        use crate::checklist::live::{Setup, Source};
        use crate::checklist::{NOTE_NO_MIC, NOTE_NO_MODEL, NOTE_NO_WHISPER};
        use marz_transcribe::models;
        let feed = std::env::var_os("MARZ_CHECKLIST_FEED").filter(|v| !v.is_empty()).map(std::path::PathBuf::from);
        let source = match feed {
            Some(f) => Source::Feed(f),
            None if mic => Source::Mic(dir.join("mic.wav")),
            None => return Err(NOTE_NO_MIC),
        };
        let data = app.path().app_data_dir().map_err(|_| NOTE_NO_MODEL)?;
        let exe_dir = std::env::current_exe().ok().and_then(|p| p.parent().map(std::path::Path::to_path_buf));
        if cfg!(debug_assertions) {
            eprintln!("[checklist] looking for whisper beside {exe_dir:?} and in {}", data.display());
        }
        let whisper = marz_transcribe::find_whisper(exe_dir.as_deref(), Some(&data)).ok_or(NOTE_NO_WHISPER)?;
        if !models::REQUIRED_MODELS.iter().all(|m| models::model_ok(&data, m)) {
            return Err(NOTE_NO_MODEL);
        }
        let prompt = topics.iter().map(|t| t.text.as_str()).collect::<Vec<_>>().join(". ");
        Ok(Setup {
            source,
            whisper,
            model: models::model_path(&data, &models::MAIN_MODEL),
            vad: Some(models::model_path(&data, &models::VAD_MODEL)),
            prompt,
        })
    }

    /// Tick a topic and log it. `id` None ticks the first open one (Ctrl+Shift+K).
    pub fn checklist_tick(app: &AppHandle, id: Option<&str>, at_us: Option<i64>, by: &str) -> Result<(), String> {
        with_live(app, |l| {
            let now = l.session.rec_us().unwrap_or(0);
            if cfg!(debug_assertions) {
                eprintln!("[checklist] tick {id:?} at {at_us:?} by {by} (now {now})");
            }
            if let Some((id, at)) = crate::checklist::tick(&mut l.checklist, id, at_us, by, now) {
                l.session.checklist_tick(&id, at, by);
            }
        })
    }

    /// Build the options and start the engine: the session, its preset ids and the mic flag.
    fn open_session(app: &AppHandle, attempt: u64, plan: Plan, append: Option<&std::path::Path>) -> Result<(Rec, Vec<String>, bool), String> {
        let mon = crate::recorder::current_monitor(app)?;
        // Record more: a normal take inside the project, `parts/N.marz`, at part 1's size, never "All day".
        let plan = if append.is_some() { Plan { all_day: false, ..plan } } else { plan };
        if let Some(root) = append {
            let text = std::fs::read_to_string(root.join("project.json")).map_err(|_| "The project to add to is gone.".to_string())?;
            let now = match plan.region {
                Some(r) => marz_capture::region::normalize_region(PxRect { x: r.x, y: r.y, w: r.w, h: r.h }, mon.width, mon.height).map(|r| (r.w, r.h)).ok(),
                None => Some(marz_capture::region::even_size(mon.width, mon.height)),
            };
            if let (Some(first), Some(now)) = (first_part_size(&text), now)
                && let Some(msg) = size_mismatch(first, now)
            {
                return Err(msg);
            }
        }
        crate::recorder::stop_meter(app); // the session opens the same mic
        let (out_dir, name) = match append {
            Some(root) => {
                let parts = root.join(marz_capture::parts::PARTS_DIR);
                std::fs::create_dir_all(&parts).map_err(|e| e.to_string())?;
                (parts, marz_capture::parts::next_part_number(root).to_string())
            }
            None => {
                let out_dir = crate::projects::default_dir(app)?;
                let name = recording_name(&local_stamp(), |n| out_dir.join(format!("{n}.marz")).exists());
                (out_dir, name)
            }
        };
        let presets: Vec<String> = plan.presets.iter().map(|p| p.id.clone()).collect();
        let mic = plan.mic_id.is_some();
        let all_day = plan.all_day;
        let opts = RecordOptions {
            out_dir,
            name,
            monitor: mon.index,
            region: plan.region.map(|r| PxRect { x: r.x, y: r.y, w: r.w, h: r.h }),
            fps: FPS,
            mic_id: plan.mic_id,
            system_audio: plan.system_audio,
            camera_id: plan.camera_id,
            cursor_hidden: plan.cursor_hidden,
            log_keys: plan.log_keys,
            presets: plan.presets,
            encoder: None,
            all_day,
        };

        disarm_setup_keys(app); // the session registers the same keys
        let tx = hotkey_sender(app);
        let ev_app = app.clone();
        let on_event = Box::new(move |e: SessionEvent| match e {
            // The state with `recording: true` is emitted once `start` returned, right after this.
            SessionEvent::Recording => {}
            SessionEvent::MicLevel(l) => {
                let _ = ev_app.emit_to(BAR, "recorder://level", l);
            }
            SessionEvent::Warning(w) => {
                let _ = ev_app.emit_to(BAR, WARNING_EVENT, w);
            }
            SessionEvent::Hotkey(h) => {
                let _ = tx.send(h);
            }
            SessionEvent::Failed(m) => {
                // Not on the session's own thread: stopping the session joins it.
                let app = ev_app.clone();
                let _ = thread::Builder::new().name("marz-failed".into()).spawn(move || failed(&app, attempt, m));
            }
        });
        let session = if all_day {
            let rules = crate::settings::load(app).never_record.unwrap_or_else(marz_capture::privacy::default_rules);
            let day = AllDayOptions {
                base: opts,
                // Debug builds: `MARZ_ALLDAY_PART_SECS` shortens the parts for checks.
                part_secs: std::env::var("MARZ_ALLDAY_PART_SECS")
                    .ok()
                    .filter(|_| cfg!(debug_assertions))
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(marz_capture::allday::PART_SECS),
                rules,
                min_free_bytes: marz_capture::allday::MIN_FREE_BYTES,
                part_name: std::sync::Arc::new(|dir: &std::path::Path| {
                    marz_capture::allday::part_name(&local_stamp(), |n| dir.join(format!("{n}.marz")).exists())
                }),
                front_feed: None,
            };
            Rec::AllDay(AllDay::start(day, on_event).map_err(|e| e.to_string())?)
        } else {
            Rec::Take(Box::new(Session::start(opts, on_event).map_err(|e| e.to_string())?))
        };
        Ok((session, presets, mic))
    }

    /// The engine cannot continue. A failure of the running recording stops it; one that came in
    /// before its session was stored is handed back by `attach`; others are ignored.
    fn failed(app: &AppHandle, attempt: u64, msg: String) {
        let route = lock(&state(app).slot).fail(attempt, msg.clone());
        if let FailRoute::Handle(live) = route {
            after_failure(app, live, msg);
        }
    }

    /// Stop a failed recording (the crash marker keeps it recoverable when the files are broken).
    /// With the recorder open the bar returns to the setup with the sentence; if it was closed
    /// meanwhile (that close found the stop busy) the main window comes back here.
    fn after_failure(app: &AppHandle, live: Live, msg: String) {
        let st = state(app);
        st.generation.fetch_add(1, Ordering::SeqCst);
        let how = finish(app, live);
        lock(&st.slot).stop_done();
        if is_open(app) {
            arm_setup_keys(app);
            emit_state(app);
            let _ = app.emit_to(BAR, FAILED_EVENT, msg);
        } else {
            crate::recorder::land(app, &how);
        }
    }

    /// Stop the recording and allow its folder (every part of an "All day") for the editor.
    fn finish(app: &AppHandle, live: Live) -> Shutdown {
        let append = live.append;
        match live.session {
            Rec::Take(s) => Shutdown::Stopped((*s).stop().map_err(|e| e.to_string()).and_then(|r| {
                // Record more: the part is adopted when the project opens again (`prepare_parts`).
                let dir = append.unwrap_or(r.dir);
                crate::projects::allow_recording(app, &dir)?;
                Ok(dir.to_string_lossy().into_owned())
            })),
            Rec::AllDay(a) => Shutdown::AllDayStopped(a.stop().map_err(|e| e.to_string()).and_then(|r| {
                for dir in &r.parts {
                    crate::projects::allow_recording(app, dir)?;
                }
                Ok(r.parts.len())
            })),
        }
    }

    fn with_live<R>(app: &AppHandle, f: impl FnOnce(&mut Live) -> R) -> Result<R, String> {
        let r = {
            let st = state(app);
            let mut g = lock(&st.slot);
            let l = g.live_mut().ok_or(NOT_RECORDING)?;
            f(l)
        };
        emit_state(app);
        Ok(r)
    }

    /// `Some(true)` pauses, `Some(false)` resumes, None toggles.
    pub fn pause(app: &AppHandle, to: Option<bool>) -> Result<(), String> {
        with_live(app, |l| {
            let pause = to.unwrap_or(!l.session.is_paused());
            if pause {
                // Pause leaves draw mode; the strokes end before the clock stops.
                if l.drawing {
                    l.session.draw_clear();
                    l.drawing = false;
                }
                l.session.pause()
            } else {
                l.session.resume()
            }
        })
    }

    /// `Some(m)` sets, None toggles.
    pub fn mute(app: &AppHandle, to: Option<bool>) -> Result<(), String> {
        with_live(app, |l| {
            let m = to.unwrap_or(!l.session.is_mic_muted());
            l.session.set_mic_muted(m);
        })
    }

    pub fn zoom(app: &AppHandle, id: Option<String>) -> Result<(), String> {
        with_live(app, |l| {
            if id.is_some() && id == l.active {
                return; // the same preset again would split its live zoom block in two
            }
            let next = next_active(l.active.as_deref(), id.as_deref(), l.session.is_paused(), &l.presets);
            let known = id.as_ref().is_none_or(|i| l.presets.contains(i));
            if known && !l.session.is_paused() {
                l.session.zoom(id.as_deref());
            }
            l.active = next;
        })
    }

    pub fn set_preset_rect(app: &AppHandle, id: &str, rect: NormRect) -> Result<(), String> {
        with_live(app, |l| l.session.set_preset_rect(id, rect))
    }

    /// Camera layout `n` (1..=5, `events::LAYOUTS`). A repeat of the current layout, and presses
    /// while paused, are not logged.
    pub fn layout(app: &AppHandle, n: u8) -> Result<(), String> {
        let Some(&name) = LAYOUTS.get(usize::from(n.saturating_sub(1))) else { return Ok(()) };
        with_live(app, |l| {
            if l.layout == name || l.session.is_paused() {
                return;
            }
            l.session.layout(name);
            l.layout = name;
        })
    }

    /// Draw mode on, off or toggled. Leaving clears the strokes (logged). Entering gives the overlay
    /// the keyboard focus; the page takes the mouse itself (`overlay_hits` grab).
    pub fn draw_mode(app: &AppHandle, to: Option<bool>) -> Result<(), String> {
        let on = with_live(app, |l| {
            let on = to.unwrap_or(!l.drawing) && !l.session.is_paused();
            if l.drawing && !on {
                l.session.draw_clear();
            }
            l.drawing = on;
            on
        })?;
        if on && let Some(w) = app.get_webview_window(OVERLAY) {
            let _ = w.set_focus();
        }
        Ok(())
    }

    /// Hide or show the cursor in the video (None toggles). Only a change is logged; works while
    /// paused (the line gets the pause time).
    pub fn hide_cursor(app: &AppHandle, to: Option<bool>) -> Result<(), String> {
        with_live(app, |l| {
            let hidden = to.unwrap_or(!l.cursor_hidden);
            if hidden != l.cursor_hidden {
                l.session.cursor_hidden(hidden);
                l.cursor_hidden = hidden;
            }
        })
    }

    /// Hide or show every recorder visual (None toggles). Screen only: no session call. Hiding
    /// leaves draw mode (the strokes end there, as with Done); draw mode entered while hidden shows
    /// the draw layer only and goes back to hidden when it is left.
    pub fn hide_all(app: &AppHandle, to: Option<bool>) -> Result<(), String> {
        with_live(app, |l| {
            let hidden = to.unwrap_or(!l.ui_hidden);
            if hidden && l.drawing {
                l.session.draw_clear();
                l.drawing = false;
            }
            l.ui_hidden = hidden;
        })
    }

    /// Log a drawing change, only while draw mode is on.
    pub fn draw_op(app: &AppHandle, op: DrawOpDto) -> Result<(), String> {
        let st = state(app);
        let g = lock(&st.slot);
        let l = g.live().ok_or(NOT_RECORDING)?;
        if !l.drawing {
            return Ok(());
        }
        match &op {
            DrawOpDto::Add { id, ago_us, stroke } => l.session.draw_add(id, *ago_us, stroke),
            DrawOpDto::Remove { id } => l.session.draw_remove(id),
            DrawOpDto::Clear => l.session.draw_clear(),
        }
        Ok(())
    }

    /// On closing the recorder (`open` already cleared): free the setup hotkeys and stop a running
    /// recording. A second close while a stop runs gets `Busy`.
    pub fn shutdown(app: &AppHandle) -> Shutdown {
        disarm_setup_keys(app);
        let st = state(app);
        let took = lock(&st.slot).take_for_stop();
        let live = match took {
            Take::Nothing => return Shutdown::Nothing,
            Take::Busy => return Shutdown::Busy,
            Take::Took(l) => l,
        };
        st.generation.fetch_add(1, Ordering::SeqCst);
        let how = finish(app, live);
        lock(&st.slot).stop_done();
        how
    }
}

#[cfg(not(windows))]
mod imp {
    use super::*;
    use tauri::AppHandle;

    const NEEDS_WINDOWS: &str = "Recording needs Windows.";

    #[derive(Default)]
    pub struct Recording;

    pub fn setup_mic_idle(_app: &AppHandle) -> bool { false }
    pub fn cancel_mic_test(_app: &AppHandle) -> bool { false }

    pub fn is_live(_app: &AppHandle) -> bool {
        false
    }
    pub fn snapshot(_app: &AppHandle) -> RecState {
        RecState::default()
    }
    pub fn set_open(_app: &AppHandle, _open: bool) {}
    pub fn set_append(_app: &AppHandle, _dir: Option<std::path::PathBuf>) {}
    pub fn arm_setup_keys(_app: &AppHandle) {}
    pub fn start(_app: &AppHandle, _plan: Plan) -> Result<(), String> {
        Err(NEEDS_WINDOWS.into())
    }
    pub fn pause(_app: &AppHandle, _to: Option<bool>) -> Result<(), String> {
        Err(NOT_RECORDING.into())
    }
    pub fn mute(_app: &AppHandle, _to: Option<bool>) -> Result<(), String> {
        Err(NOT_RECORDING.into())
    }
    pub fn zoom(_app: &AppHandle, _id: Option<String>) -> Result<(), String> {
        Err(NOT_RECORDING.into())
    }
    pub fn set_preset_rect(_app: &AppHandle, _id: &str, _rect: NormRect) -> Result<(), String> {
        Err(NOT_RECORDING.into())
    }
    pub fn draw_mode(_app: &AppHandle, _to: Option<bool>) -> Result<(), String> {
        Err(NOT_RECORDING.into())
    }
    pub fn draw_op(_app: &AppHandle, _op: DrawOpDto) -> Result<(), String> {
        Err(NOT_RECORDING.into())
    }
    pub fn hide_cursor(_app: &AppHandle, _to: Option<bool>) -> Result<(), String> {
        Err(NOT_RECORDING.into())
    }
    pub fn hide_all(_app: &AppHandle, _to: Option<bool>) -> Result<(), String> {
        Err(NOT_RECORDING.into())
    }
    pub fn checklist_tick(_app: &AppHandle, _id: Option<&str>, _at_us: Option<i64>, _by: &str) -> Result<(), String> {
        Err(NOT_RECORDING.into())
    }
    pub fn shutdown(_app: &AppHandle) -> Shutdown {
        Shutdown::Nothing
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dto(mode: &str, presets: Vec<PresetDto>) -> RecordOptionsDto {
        RecordOptionsDto {
            mode: mode.into(),
            region: Rect { x: 10, y: 20, w: 1280, h: 720 },
            mic_id: Some("mic".into()),
            system_audio: false,
            camera_id: None,
            cursor_hidden: true,
            log_keys: false,
            presets,
            checklist: vec![],
            all_day: false,
            hide_all: false,
        }
    }

    #[test]
    fn start_hidden_is_off_for_older_pages() {
        let old = r#"{"mode":"full","region":{"x":0,"y":0,"w":10,"h":10},"micId":null,"cursorHidden":false,"presets":[]}"#;
        let dto: RecordOptionsDto = serde_json::from_str(old).unwrap();
        assert!(!plan(dto).unwrap().hide_all);
        let new = old.replace("\"presets\"", "\"hideAll\":true,\"presets\"");
        let dto: RecordOptionsDto = serde_json::from_str(&new).unwrap();
        assert!(plan(dto).unwrap().hide_all);
    }

    #[test]
    fn all_day_drops_camera_sound_keys_and_checklist() {
        let mut d = dto("full", vec![p("p1", "Code", 0.1)]);
        d.all_day = true;
        d.camera_id = Some("cam".into());
        d.system_audio = true;
        d.log_keys = true;
        d.checklist = vec!["Intro".into()];
        let pl = plan(d).unwrap();
        assert!(pl.all_day);
        assert_eq!((pl.camera_id, pl.system_audio, pl.log_keys, pl.checklist.len()), (None, false, false, 0));
        assert_eq!(pl.mic_id.as_deref(), Some("mic"), "the voice is the point");
        assert_eq!(pl.presets.len(), 1);
    }

    #[test]
    fn all_day_saved_counts_parts() {
        assert_eq!(all_day_saved(1), "All day saved: 1 part. Raw files stay on this laptop.");
        assert_eq!(all_day_saved(16), "All day saved: 16 parts. Raw files stay on this laptop.");
    }

    fn p(id: &str, name: &str, x: f64) -> PresetDto {
        PresetDto { id: id.into(), name: name.into(), rect: NormRect { x, y: 0.1, w: 0.3, h: 0.3 } }
    }

    #[test]
    fn plan_keeps_the_region_except_in_full_screen_and_sorts_presets() {
        let pl = plan(dto("region", vec![p("p2", "Terminal output", 0.5), p("p1", " ", 0.1)])).unwrap();
        assert_eq!(pl.region, Some(Rect { x: 10, y: 20, w: 1280, h: 720 }));
        assert_eq!(pl.presets.iter().map(|z| (z.id.as_str(), z.name.as_str())).collect::<Vec<_>>(), [("p1", "Zoom 1"), ("p2", "Terminal output")]);
        assert_eq!(pl.mic_id.as_deref(), Some("mic"));
        assert_eq!(pl.camera_id, None);
        let mut with_cam = dto("full", vec![]);
        with_cam.camera_id = Some("cam".into());
        assert_eq!(plan(with_cam).unwrap().camera_id.as_deref(), Some("cam"));
        assert!(pl.cursor_hidden);
        assert!(!pl.log_keys);
        let mut with_keys = dto("full", vec![]);
        with_keys.log_keys = true;
        assert!(plan(with_keys).unwrap().log_keys);
        assert_eq!(plan(dto("full", vec![])).unwrap().region, None);
        assert!(plan(dto("window", vec![])).is_err());
        let mut with_list = dto("full", vec![]);
        with_list.checklist = vec![" Pricing ".into(), "".into()];
        assert_eq!(plan(with_list).unwrap().checklist.iter().map(|t| (t.id.as_str(), t.text.as_str())).collect::<Vec<_>>(), [("c1", "Pricing")]);
    }

    #[test]
    fn plan_refuses_bad_presets() {
        for bad in [p("1", "a", 0.1), p("p0", "a", 0.1), p("p10", "a", 0.1), p("p3", "a", 0.8), p("p3", "a", f64::NAN)] {
            assert_eq!(plan(dto("region", vec![bad])), Err(PRESET_INVALID.to_string()));
        }
        assert!(plan(dto("region", vec![p("p1", "a", 0.1), p("p1", "b", 0.2)])).is_err());
    }

    #[test]
    fn record_more_keeps_part_one_size() {
        assert_eq!(first_part_size(r#"{"source":{"width":1920,"height":1080,"fps":60}}"#), Some((1920, 1080)));
        let parts = r#"{"source":{"width":9,"height":9},"parts":[{"source":{"width":2560,"height":1440}},{"source":{"width":1,"height":1}}]}"#;
        assert_eq!(first_part_size(parts), Some((2560, 1440)));
        assert_eq!(size_mismatch((1920, 1080), (1920, 1080)), None);
        assert_eq!(
            size_mismatch((1920, 1080), (1280, 720)).as_deref(),
            Some("Record more needs the same capture size as the first part (1920 x 1080). Pick that area and record again.")
        );
    }

    #[test]
    fn recording_names_count_up_when_taken() {
        assert_eq!(recording_name("2026-11-17 16.31", |_| false), "2026-11-17 16.31 Recording");
        let taken = ["2026-11-17 16.31 Recording", "2026-11-17 16.31 Recording 2"];
        assert_eq!(recording_name("2026-11-17 16.31", |n| taken.contains(&n)), "2026-11-17 16.31 Recording 3");
    }

    #[test]
    fn hotkey_n_maps_to_preset_pn() {
        assert_eq!(preset_id(1), "p1");
        assert_eq!(preset_id(9), "p9");
    }

    #[test]
    fn active_preset_follows_the_session_rules() {
        let ids = vec!["p1".to_string(), "p2".to_string()];
        assert_eq!(next_active(None, Some("p1"), false, &ids), Some("p1".into()));
        assert_eq!(next_active(Some("p1"), Some("p2"), false, &ids), Some("p2".into()));
        assert_eq!(next_active(Some("p1"), Some("p5"), false, &ids), Some("p1".into()), "unknown preset ignored");
        assert_eq!(next_active(Some("p1"), None, false, &ids), None);
        assert_eq!(next_active(Some("p1"), None, true, &ids), Some("p1".into()), "ignored while paused");
        assert_eq!(next_active(None, Some("p2"), true, &ids), None);
    }

    #[test]
    fn a_second_stop_while_one_runs_is_busy_and_a_stop_after_it_finds_nothing() {
        let mut s: Slot<&str> = Slot::default();
        s.begin_start(1).unwrap();
        assert_eq!(s.attach(1, "rec"), None);
        assert_eq!(s.take_for_stop(), Take::Took("rec"));
        assert_eq!(s.take_for_stop(), Take::Busy, "button plus Ctrl+Shift+R");
        assert!(s.begin_start(2).is_err(), "no new start while the files are being finished");
        s.stop_done();
        assert_eq!(s.take_for_stop(), Take::Nothing);
        assert!(s.begin_start(2).is_ok());
    }

    #[test]
    fn a_failure_before_the_session_is_stored_comes_back_from_attach() {
        let mut s: Slot<&str> = Slot::default();
        s.begin_start(7).unwrap();
        assert_eq!(s.fail(7, "The video encoder stopped.".into()), FailRoute::Deferred);
        assert_eq!(s.attach(7, "rec"), Some(("rec", "The video encoder stopped.".to_string())));
        assert!(s.live().is_none());
        assert_eq!(s.take_for_stop(), Take::Busy, "the failure path is stopping it");
        s.stop_done();
        assert_eq!(s.take_for_stop(), Take::Nothing);
    }

    #[test]
    fn a_failure_of_the_running_recording_is_handled_once() {
        let mut s: Slot<&str> = Slot::default();
        s.begin_start(1).unwrap();
        s.attach(1, "rec");
        assert_eq!(s.fail(1, "x".into()), FailRoute::Handle("rec"));
        assert_eq!(s.fail(1, "x".into()), FailRoute::Ignored);
        assert_eq!(s.take_for_stop(), Take::Busy, "a close during the failure stop leaves Home to it");
    }

    #[test]
    fn failures_of_other_attempts_or_during_a_stop_are_ignored() {
        let mut s: Slot<&str> = Slot::default();
        s.begin_start(1).unwrap();
        s.attach(1, "rec");
        assert_eq!(s.fail(2, "old".into()), FailRoute::Ignored);
        assert_eq!(s.take_for_stop(), Take::Took("rec"));
        assert_eq!(s.fail(1, "during stop".into()), FailRoute::Ignored);
        s.stop_done();
        // a failed start leaves nothing pending for the next one
        s.begin_start(3).unwrap();
        assert_eq!(s.fail(3, "mic".into()), FailRoute::Deferred);
        s.start_failed();
        s.begin_start(4).unwrap();
        assert_eq!(s.attach(4, "next"), None);
        assert_eq!(s.live(), Some(&"next"));
    }

    #[test]
    fn mic_test_and_recording_start_reserve_the_same_device() {
        let mut slot = Slot::<()>::default();
        let cancellation = slot.begin_mic_test().unwrap();
        assert!(slot.begin_mic_test().is_err());
        assert!(slot.begin_start(1).is_err());
        assert!(slot.cancel_mic_test());
        assert!(!slot.cancel_mic_test());
        assert!(cancellation.load(Ordering::Acquire));
        assert!(slot.begin_start(2).is_err()); // cancelled but device is still closing
        slot.finish_mic_test();
        assert!(slot.begin_start(3).is_ok());
        assert!(slot.begin_mic_test().is_err());
        slot.start_failed();
        assert!(slot.begin_mic_test().is_ok());
    }

    #[test]
    fn only_one_start_at_a_time() {
        let mut s: Slot<&str> = Slot::default();
        s.begin_start(1).unwrap();
        assert_eq!(s.begin_start(2), Err("The recording is starting.".to_string()));
        assert!(s.is_starting());
        s.attach(1, "rec");
        assert_eq!(s.begin_start(2), Err("A recording is already running.".to_string()));
    }
}
