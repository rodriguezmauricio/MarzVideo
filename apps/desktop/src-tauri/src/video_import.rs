use crate::projects;
use marz_capture::events::{EventLog, EventsHeader};
use marz_capture::project::{MicMeta, ProjectMeta, iso_utc_now, project_json, write_atomic};
use marz_export::tools::{command, find_ffmpeg, find_ffprobe};
use serde::{Deserialize, Serialize};
use std::fs::{self, File};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Emitter, State, WebviewWindow};
use tauri_plugin_dialog::DialogExt;

const EVENT: &str = "video-import://progress";
const MIC: &str = "mic.wav";
const SCREEN: &str = "screen.mp4";
const MAX_SCREEN_BYTES: u64 = 1_500_000_000;
const IMPORT_FILES: &[&str] = &[SCREEN, MIC, "events.jsonl", "project.json", "project.json.tmp"];
const RUNNING: u8 = 0;
const CANCELLED: u8 = 1;
const PUBLISHING: u8 = 2;

#[derive(Default)]
pub(crate) struct Imports(Mutex<ImportState>, Condvar);

#[derive(Default)]
struct ImportState {
    next_id: u64,
    picking: bool,
    selection: Option<Selection>,
    active: Option<(u64, Arc<Job>)>,
}

#[derive(Clone)]
struct Selection {
    id: u64,
    path: PathBuf,
}

#[derive(Default)]
struct Job(AtomicU8);

impl Job {
    fn check(&self) -> Result<(), ImportError> {
        if self.0.load(Ordering::Acquire) == CANCELLED { Err(ImportError::Cancelled) } else { Ok(()) }
    }

    fn cancel(&self) -> bool {
        self.0.compare_exchange(RUNNING, CANCELLED, Ordering::AcqRel, Ordering::Acquire).is_ok()
    }

    fn publish(&self) -> Result<(), ImportError> {
        self.0
            .compare_exchange(RUNNING, PUBLISHING, Ordering::AcqRel, Ordering::Acquire)
            .map(|_| ())
            .map_err(|_| ImportError::Cancelled)
    }
}

impl Imports {
    fn begin(&self, id: u64) -> Result<(Selection, Active<'_>), String> {
        let mut state = self.0.lock().map_err(|e| e.to_string())?;
        if state.active.is_some() || state.picking {
            return Err("An import is already in progress.".into());
        }
        let selected =
            state.selection.as_ref().filter(|s| s.id == id).cloned().ok_or("Choose the MP4 again to import it.")?;
        let job = Arc::new(Job::default());
        state.active = Some((id, job.clone()));
        Ok((selected, Active { imports: self, job, succeeded: false }))
    }

    pub(crate) fn cancel(&self, id: Option<u64>) -> bool {
        self.0.lock().is_ok_and(|state| {
            state.active.as_ref().is_some_and(|(active_id, job)| id.is_none_or(|id| id == *active_id) && job.cancel())
        })
    }

    pub(crate) fn cancel_on_exit(&self) {
        self.cancel(None);
        if let Ok(state) = self.0.lock() {
            let _ = self.1.wait_timeout_while(state, Duration::from_secs(2), |state| state.active.is_some());
        }
    }
}

struct Active<'a> {
    imports: &'a Imports,
    job: Arc<Job>,
    succeeded: bool,
}

impl Drop for Active<'_> {
    fn drop(&mut self) {
        if let Ok(mut state) = self.imports.0.lock() {
            state.active = None;
            if self.succeeded {
                state.selection = None;
            }
            self.imports.1.notify_all();
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PickedVideo {
    selection_id: u64,
    name: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ImportedVideo {
    dir: String,
    has_audio: bool,
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
enum Phase {
    Checking,
    PreparingVideo,
    PreparingAudio,
    Saving,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct Progress {
    selection_id: u64,
    phase: Phase,
    #[serde(skip_serializing_if = "Option::is_none")]
    percent: Option<u8>,
}

#[tauri::command(async)]
pub(crate) fn pick_import_video(
    app: AppHandle,
    window: WebviewWindow,
    imports: State<'_, Imports>,
) -> Result<Option<PickedVideo>, String> {
    {
        let mut state = imports.0.lock().map_err(|e| e.to_string())?;
        if state.active.is_some() || state.picking {
            return Err("An import is already in progress.".into());
        }
        state.picking = true;
    }
    let picked = app
        .dialog()
        .file()
        .set_title("Choose an MP4 to import")
        .set_parent(&window)
        .add_filter("MP4 video", &["mp4"])
        .blocking_pick_file();
    let mut state = imports.0.lock().map_err(|e| e.to_string())?;
    state.picking = false;
    let Some(picked) = picked else {
        return Ok(None);
    };
    let path = picked.into_path().map_err(|e| e.to_string())?;
    if !path.is_file() || !path.extension().is_some_and(|e| e.eq_ignore_ascii_case("mp4")) {
        return Err("Choose an MP4 video file.".into());
    }
    let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    state.next_id += 1;
    let selection_id = state.next_id;
    state.selection = Some(Selection { id: selection_id, path });
    Ok(Some(PickedVideo { selection_id, name }))
}

#[tauri::command]
pub(crate) fn cancel_video_import(imports: State<'_, Imports>, selection_id: u64) -> bool {
    imports.cancel(Some(selection_id))
}

#[tauri::command(async)]
pub(crate) fn import_video(
    app: AppHandle,
    imports: State<'_, Imports>,
    selection_id: u64,
) -> Result<Option<ImportedVideo>, String> {
    let (selected, mut active) = imports.begin(selection_id)?;
    let root = projects::default_dir(&app)?;
    let report = |phase, percent| {
        let _ = app.emit(EVENT, Progress { selection_id, phase, percent });
    };
    let result = import_from(&root, &selected.path, &active.job, &report, |dir| {
        projects::allow_recording(&app, dir).map_err(ImportError::Failed)
    });
    match result {
        Ok((dir, has_audio)) => {
            active.succeeded = true;
            Ok(Some(ImportedVideo { dir: dir.to_string_lossy().into_owned(), has_audio }))
        }
        Err(ImportError::Cancelled) => Ok(None),
        Err(ImportError::Failed(reason)) => Err(reason),
    }
}

#[derive(Debug)]
enum ImportError {
    Cancelled,
    Failed(String),
}

fn file_error(action: &str, error: impl std::fmt::Display) -> ImportError {
    ImportError::Failed(format!("{action}: {error}"))
}

#[derive(Default, Deserialize)]
struct Probe {
    #[serde(default)]
    streams: Vec<Stream>,
    #[serde(default)]
    format: Format,
}

#[derive(Default, Deserialize)]
struct Format {
    start_time: Option<String>,
    duration: Option<String>,
}

#[derive(Default, Deserialize)]
struct Stream {
    index: u32,
    #[serde(default)]
    codec_type: String,
    codec_name: Option<String>,
    pix_fmt: Option<String>,
    field_order: Option<String>,
    width: Option<u32>,
    height: Option<u32>,
    avg_frame_rate: Option<String>,
    r_frame_rate: Option<String>,
    sample_aspect_ratio: Option<String>,
    channels: Option<u8>,
    start_time: Option<String>,
    duration: Option<String>,
    #[serde(default)]
    disposition: Disposition,
    #[serde(default)]
    side_data_list: Vec<SideData>,
}

#[derive(Default, Deserialize)]
struct Disposition {
    #[serde(default)]
    default: u8,
    #[serde(default)]
    attached_pic: u8,
}

#[derive(Deserialize)]
struct SideData {
    rotation: Option<i16>,
}

impl Probe {
    fn video(&self) -> Option<&Stream> {
        self.streams
            .iter()
            .filter(|s| s.codec_type == "video" && s.disposition.attached_pic == 0)
            .max_by_key(|s| (s.disposition.default, std::cmp::Reverse(s.index)))
    }

    fn audio(&self) -> Option<&Stream> {
        self.streams
            .iter()
            .filter(|s| s.codec_type == "audio")
            .max_by_key(|s| (s.disposition.default, std::cmp::Reverse(s.index)))
    }

    fn timing(&self, stream: &Stream) -> Timing {
        let format_start = time_us(self.format.start_time.as_deref()).unwrap_or(0);
        let start = time_us(stream.start_time.as_deref()).unwrap_or(format_start);
        let duration = time_us(stream.duration.as_deref()).filter(|d| *d > 0).unwrap_or_else(|| {
            time_us(self.format.duration.as_deref()).unwrap_or(0).saturating_sub(start.saturating_sub(format_start))
        });
        Timing { start, duration }
    }
}

#[derive(Clone, Copy)]
struct Timing {
    start: i64,
    duration: i64,
}

impl Timing {
    fn end(self) -> i64 {
        self.start + self.duration
    }
}

fn time_us(value: Option<&str>) -> Option<i64> {
    let seconds = value?.parse::<f64>().ok()?;
    // A generous bound also keeps arithmetic on untrusted metadata inside integer limits.
    (seconds.is_finite() && seconds.abs() <= 86_400_000.0).then(|| (seconds * 1_000_000.0).round() as i64)
}

fn ratio(value: Option<&str>, separator: char) -> Option<f64> {
    let (a, b) = value?.split_once(separator)?;
    let result = a.parse::<f64>().ok()? / b.parse::<f64>().ok()?;
    (result.is_finite() && result > 0.0).then_some(result)
}

struct VideoPlan {
    width: u32,
    height: u32,
    fps: u32,
    origin: i64,
    duration: i64,
    head: i64,
    tail: i64,
    copy: bool,
}

fn plan(probe: &Probe, video: &Stream, audio: Option<&Stream>, source_bytes: u64) -> Result<VideoPlan, ImportError> {
    let timing = probe.timing(video);
    let dimensions = video.width.zip(video.height).filter(|(w, h)| *w >= 2 && *h >= 2);
    let Some((source_width, source_height)) = dimensions.filter(|_| timing.duration > 0) else {
        return Err(ImportError::Failed("This MP4 has no readable video frames or duration.".into()));
    };
    let audio_timing = audio.map(|stream| probe.timing(stream));
    let origin = audio_timing.map_or(timing.start, |a| a.start.min(timing.start));
    let end = audio_timing.map_or(timing.end(), |a| a.end().max(timing.end()));
    let duration = end - origin;
    if let Some(stream) = audio {
        let channels = u64::from(stream.channels.unwrap_or(2).clamp(1, 2));
        if (duration as u64 / 1000) * 96 * channels > u64::from(u32::MAX) - 1024 {
            return Err(ImportError::Failed("This video's audio is too long to save as an editable WAV.".into()));
        }
    }
    let source_rate = ratio(video.avg_frame_rate.as_deref(), '/');
    let nominal_rate = ratio(video.r_frame_rate.as_deref(), '/');
    let fps = source_rate.or(nominal_rate).unwrap_or(30.0).round().clamp(1.0, 60.0) as u32;
    let sar = ratio(video.sample_aspect_ratio.as_deref(), ':').unwrap_or(1.0);
    let rotation = video.side_data_list.iter().find_map(|s| s.rotation).unwrap_or(0).rem_euclid(360);
    let (mut width, mut height) = (f64::from(source_width) * sar, f64::from(source_height));
    if matches!(rotation, 90 | 270) {
        (width, height) = (height, width);
    }
    let (max_w, max_h) = if width >= height { (3840.0, 2160.0) } else { (2160.0, 3840.0) };
    let scale = (max_w / width).min(max_h / height).min(1.0);
    let even = |axis: f64| ((axis * scale / 2.0).floor() as u32 * 2).max(2);
    let (width, height) = (even(width), even(height));
    let head = timing.start - origin;
    let tail = end - timing.end();
    let copy = source_bytes <= MAX_SCREEN_BYTES
        && video.codec_name.as_deref() == Some("h264")
        && video.pix_fmt.as_deref() == Some("yuv420p")
        && video.field_order.as_deref().is_none_or(|field| matches!(field, "progressive" | "unknown"))
        && timing.start == 0
        && head == 0
        && tail == 0
        && rotation == 0
        && sar == 1.0
        && width == source_width
        && height == source_height
        && source_rate.is_some_and(|r| (r - f64::from(fps)).abs() < 0.0001)
        && nominal_rate == source_rate;
    Ok(VideoPlan { width, height, fps, origin, duration, head, tail, copy })
}

fn probe(ffprobe: &Path, path: &Path, job: &Job) -> Result<Probe, ImportError> {
    let mut cmd = command(ffprobe);
    cmd.args(["-v", "error", "-f", "mov", "-protocol_whitelist", "file",
        "-show_entries", "stream=index,codec_type,codec_name,pix_fmt,field_order,width,height,avg_frame_rate,r_frame_rate,sample_aspect_ratio,channels,start_time,duration:stream_disposition=default,attached_pic:stream_side_data=rotation:format=start_time,duration",
        "-of", "json", "-i"]).arg(path);
    let stdout = run_tool(cmd, job, "Could not read this MP4", None)?;
    serde_json::from_str(&stdout).map_err(|e| file_error("Could not read video details", e))
}

fn run_tool(
    mut cmd: Command,
    job: &Job,
    action: &str,
    progress: Option<(i64, &(dyn Fn(u8) + Sync))>,
) -> Result<String, ImportError> {
    job.check()?;
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| file_error(action, e))?;
    let stdout = child.stdout.take().expect("piped stdout");
    let stderr = child.stderr.take().expect("piped stderr");
    thread::scope(|scope| {
        let out = scope.spawn(move || {
            let mut last = None;
            let mut text = String::new();
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if let Some((total, emit)) = progress {
                    if let Some(us) = line.strip_prefix("out_time_us=").and_then(|v| v.parse::<i64>().ok()) {
                        let percent = ((100.0 * us as f64 / total.max(1) as f64) as u8).min(99);
                        if last.is_none_or(|previous| percent > previous) {
                            emit(percent);
                            last = Some(percent);
                        }
                    }
                } else {
                    text.push_str(&line);
                    text.push('\n');
                }
            }
            text
        });
        let err = scope.spawn(move || {
            BufReader::new(stderr)
                .lines()
                .map_while(Result::ok)
                .filter(|s| !s.trim().is_empty())
                .take(4)
                .collect::<Vec<_>>()
                .join(" ")
        });
        let status = loop {
            if let Err(cancelled) = job.check() {
                let _ = child.kill();
                let _ = child.wait();
                return Err(cancelled);
            }
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) => thread::sleep(Duration::from_millis(80)),
                Err(error) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(file_error(action, error));
                }
            }
        };
        let details = err.join().unwrap_or_default();
        let data = out.join().unwrap_or_default();
        job.check()?;
        if status.success() {
            Ok(data)
        } else {
            // The console detail is short and actionable, especially for missing codecs and full disks.
            let detail = if details.is_empty() { status.to_string() } else { details.chars().take(360).collect() };
            Err(ImportError::Failed(format!("{action}. {detail}")))
        }
    })
}

fn input_command(ffmpeg: &Path, path: &Path) -> Command {
    let mut cmd = command(ffmpeg);
    cmd.args([
        "-hide_banner",
        "-nostdin",
        "-v",
        "error",
        "-n",
        "-progress",
        "pipe:1",
        "-nostats",
        "-abort_on",
        "empty_output",
        "-copyts",
        "-f",
        "mov",
        "-protocol_whitelist",
        "file",
        "-i",
    ])
    .arg(path);
    cmd
}

fn video_command(ffmpeg: &Path, source: &Path, target: &Path, index: u32, vp: &VideoPlan, encoder: &str) -> Command {
    let mut cmd = input_command(ffmpeg, source);
    cmd.args(["-map", &format!("0:{index}"), "-an", "-sn", "-dn", "-map_metadata", "-1", "-map_chapters", "-1"]);
    if vp.copy {
        cmd.args(["-c:v", "copy", "-avoid_negative_ts", "make_zero"]);
    } else {
        let frames = |us: i64| (us * i64::from(vp.fps) + 999_999) / 1_000_000;
        let filter = format!(
            "setpts=PTS-STARTPTS,fps={},scale={}:{},setsar=1,tpad=start_mode=clone:start={}:stop_mode=clone:stop={},trim=duration={:.6},setpts=PTS-STARTPTS",
            vp.fps,
            vp.width,
            vp.height,
            frames(vp.head),
            frames(vp.tail) + 2,
            vp.duration as f64 / 1e6,
        );
        // Export's decoder currently indexes the whole managed MP4 in memory. Keep long imports
        // inside that limit while allowing normal short videos to use their full CRF quality.
        let rate = ((MAX_SCREEN_BYTES - 120_000_000) as f64 * 8.0 / (vp.duration as f64 / 1e6))
            .clamp(128_000.0, 18_000_000.0) as u64;
        cmd.args(["-vf", &filter, "-c:v", encoder]);
        match encoder {
            "h264_nvenc" => {
                cmd.args(["-preset", "p4", "-rc", "vbr", "-cq", "22", "-b:v", &(rate * 3 / 4).to_string()]);
            }
            "libx264" => {
                cmd.args(["-preset", "veryfast", "-crf", "20"]);
            }
            _ => {
                cmd.args(["-b:v", &(rate * 3 / 4).to_string()]);
            }
        }
        cmd.args([
            "-pix_fmt",
            "yuv420p",
            "-maxrate",
            &rate.to_string(),
            "-bufsize",
            &(rate * 2).to_string(),
            "-g",
            &(vp.fps * 2).to_string(),
            "-bf",
            "0",
        ]);
    }
    cmd.args([
        "-movflags",
        "+empty_moov+frag_keyframe+default_base_moof",
        "-use_editlist",
        "0",
        "-frag_duration",
        "1000000",
        "-f",
        "mp4",
    ])
    .arg(target);
    cmd
}

fn prepare_video(
    ffmpeg: &Path,
    source: &Path,
    target: &Path,
    index: u32,
    vp: &VideoPlan,
    job: &Job,
    report: &(impl Fn(u8) + Sync),
) -> Result<(), ImportError> {
    let encoder = if vp.copy { "copy".into() } else { marz_capture::ffmpeg::probe_encoder(ffmpeg) };
    let run = |encoder| {
        run_tool(
            video_command(ffmpeg, source, target, index, vp, encoder),
            job,
            "Could not prepare the video track",
            Some((vp.duration, report)),
        )
    };
    match run(&encoder) {
        Err(ImportError::Failed(_)) if !vp.copy && encoder != "libx264" => {
            if let Err(e) = fs::remove_file(target) {
                if e.kind() != std::io::ErrorKind::NotFound {
                    return Err(file_error("Could not clear the incomplete video track", e));
                }
            }
            report(0);
            run("libx264")?;
        }
        result => {
            result?;
        }
    }
    if fs::metadata(target).map_err(|e| file_error("Could not check the video track", e))?.len() > MAX_SCREEN_BYTES {
        return Err(ImportError::Failed("The prepared video exceeds the size this editor can safely open.".into()));
    }
    Ok(())
}

fn prepare_audio(
    ffmpeg: &Path,
    source: &Path,
    target: &Path,
    stream: &Stream,
    vp: &VideoPlan,
    job: &Job,
    report: &(impl Fn(u8) + Sync),
) -> Result<(), ImportError> {
    let mut cmd = input_command(ffmpeg, source);
    let duration = vp.duration as f64 / 1e6;
    let origin = vp.origin as f64 / 1e6;
    let filter = format!(
        "asetpts=PTS-({origin:.6})/TB,aresample=48000:async=1:first_pts=0,apad=whole_dur={duration:.6},atrim=duration={duration:.6},asetpts=N/SR/TB"
    );
    cmd.args([
        "-map",
        &format!("0:{}", stream.index),
        "-vn",
        "-sn",
        "-dn",
        "-map_metadata",
        "-1",
        "-map_chapters",
        "-1",
        "-af",
        &filter,
        "-ac",
        &stream.channels.unwrap_or(2).clamp(1, 2).to_string(),
        "-c:a",
        "pcm_s16le",
        "-f",
        "wav",
    ])
    .arg(target);
    run_tool(cmd, job, "Could not prepare the audio track", Some((vp.duration, report)))?;
    Ok(())
}

static UNIQUE: AtomicU64 = AtomicU64::new(0);

fn import_id() -> String {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
    format!("import-{now}-{}-{}", std::process::id(), UNIQUE.fetch_add(1, Ordering::Relaxed))
}

struct OwnedProject {
    path: PathBuf,
    committed: bool,
}

impl OwnedProject {
    fn new(path: PathBuf) -> std::io::Result<Self> {
        fs::create_dir(&path)?;
        Ok(Self { path, committed: false })
    }
}

impl Drop for OwnedProject {
    fn drop(&mut self) {
        if self.committed {
            return;
        }
        // Only app-owned filenames in a directory this job created. Never recurse, even if an
        // unrelated process puts more files there during the import.
        for file in IMPORT_FILES {
            let _ = fs::remove_file(self.path.join(file));
        }
        let _ = fs::remove_dir(&self.path);
    }
}

fn base_name(source: &Path) -> String {
    let valid = source
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .chars()
        .take(96)
        .map(|ch| if ch.is_control() || "<>:\"/\\|?*".contains(ch) { '_' } else { ch })
        .collect::<String>();
    let trimmed = valid.trim_matches(|c: char| c.is_whitespace() || c == '.');
    if trimmed.is_empty() {
        return "Imported video".into();
    }
    let base = trimmed.split('.').next().unwrap_or_default().to_ascii_uppercase();
    let digit = |n: &str| n.len() == 1 && matches!(n.as_bytes()[0], b'1'..=b'9');
    let reserved = matches!(base.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || base.strip_prefix("COM").is_some_and(digit)
        || base.strip_prefix("LPT").is_some_and(digit);
    if reserved { format!("Imported {trimmed}") } else { trimmed.into() }
}

fn reserve(root: &Path, base: &str) -> Result<(OwnedProject, String), ImportError> {
    for number in 1..=9999 {
        let name = if number == 1 { base.to_string() } else { format!("{base} {number}") };
        match OwnedProject::new(root.join(format!("{name}.marz"))) {
            Ok(dir) => return Ok((dir, name)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => {
                return Err(file_error("Could not create a project in the Projects folder", e));
            }
        }
    }
    Err(ImportError::Failed("Too many projects use this video name.".into()))
}

fn import_from(
    root: &Path,
    source: &Path,
    job: &Job,
    report: &(impl Fn(Phase, Option<u8>) + Sync),
    allow: impl FnOnce(&Path) -> Result<(), ImportError>,
) -> Result<(PathBuf, bool), ImportError> {
    report(Phase::Checking, None);
    job.check()?;
    let source_bytes =
        fs::metadata(source).ok().filter(|m| m.is_file()).map(|m| m.len()).ok_or_else(|| {
            ImportError::Failed("The selected MP4 is missing or cannot be read. Choose it again.".into())
        })?;
    let ffmpeg = find_ffmpeg().map_err(|_| {
        ImportError::Failed("FFmpeg is missing. Install FFmpeg or set MARZ_FFMPEG to import MP4 videos.".into())
    })?;
    let ffprobe = find_ffprobe().map_err(|_| {
        ImportError::Failed("FFprobe is missing. Install FFmpeg or set MARZ_FFPROBE to import MP4 videos.".into())
    })?;
    let source_probe = probe(&ffprobe, source, job)?;
    let video = source_probe.video().ok_or_else(|| ImportError::Failed("This MP4 has no video track.".into()))?;
    let audio = source_probe.audio();
    let vp = plan(&source_probe, video, audio, source_bytes)?;

    let id = import_id();
    let stage = OwnedProject::new(root.join(format!(".marz-{id}")))
        .map_err(|e| file_error("Could not prepare the import in the Projects folder", e))?;
    report(Phase::PreparingVideo, Some(0));
    prepare_video(&ffmpeg, source, &stage.path.join(SCREEN), video.index, &vp, job, &|p| {
        report(Phase::PreparingVideo, Some(p))
    })?;
    let prepared = probe(&ffprobe, &stage.path.join(SCREEN), job)?;
    let output_video =
        prepared.video().ok_or_else(|| ImportError::Failed("Preparing the MP4 produced no video frames.".into()))?;
    let prepared_duration = prepared.timing(output_video).duration;
    if output_video.width != Some(vp.width)
        || output_video.height != Some(vp.height)
        || prepared_duration <= 0
        || prepared_duration + 1_000_000 / i64::from(vp.fps) < vp.duration
    {
        return Err(ImportError::Failed("The prepared video track has unexpected dimensions or timing.".into()));
    }
    if let Some(audio) = audio {
        report(Phase::PreparingAudio, Some(0));
        prepare_audio(&ffmpeg, source, &stage.path.join(MIC), audio, &vp, job, &|p| {
            report(Phase::PreparingAudio, Some(p))
        })?;
    }

    job.check()?;
    report(Phase::Saving, None);
    let (mut destination, name) = reserve(root, &base_name(source))?;
    let created_at = iso_utc_now();
    let meta = ProjectMeta {
        id,
        name,
        created_at: created_at.clone(),
        duration_us: vp.duration,
        width: vp.width,
        height: vp.height,
        fps: vp.fps,
        screen_offset_us: 0,
        mic: audio.map(|_| MicMeta { offset_us: 0 }),
        system_audio: false,
        camera: None,
        cursor_hidden: false,
        presets: Vec::new(),
        zooms: Vec::new(),
        all_day: false,
    };
    let mut doc = project_json(&meta);
    doc["source"]["cursor"] = "baked".into();
    doc["source"]["origin"] = "import".into();
    doc["edits"]["audio"] = serde_json::json!({ "denoise": false });
    let text =
        serde_json::to_string_pretty(&doc).map_err(|e| file_error("Could not write imported project metadata", e))?;
    write_atomic(&stage.path, "project.json", &text)
        .map_err(|e| file_error("Could not save imported project details", e))?;
    let header = EventsHeader { width: vp.width, height: vp.height, fps: vp.fps, started_at: created_at };
    let log_file = File::create(stage.path.join("events.jsonl"))
        .map_err(|e| file_error("Could not create the imported project event log", e))?;
    EventLog::new(log_file, header, (0, 0), vp.fps)
        .map_err(|e| file_error("Could not write the imported project event log", e))?;

    // No project is visible to Home until the manifest rename. Cancellation during the staging
    // phase leaves neither media nor a project entry behind.
    job.publish()?;
    for file in [SCREEN, MIC, "events.jsonl", "project.json"] {
        if file != MIC || audio.is_some() {
            fs::rename(stage.path.join(file), destination.path.join(file))
                .map_err(|e| file_error("Could not finish saving the imported project", e))?;
        }
    }
    allow(&destination.path)?;
    destination.committed = true;
    Ok((destination.path.clone(), audio.is_some()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    struct Scratch(PathBuf);

    impl Scratch {
        fn new() -> Self {
            let path = std::env::temp_dir().join(import_id());
            fs::create_dir(&path).unwrap();
            Self(path)
        }

        fn source(&self) -> PathBuf {
            self.0.join("Sample video.mp4")
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            for path in ["Sample video.marz", "Sample video 2.marz"] {
                let _owned = OwnedProject { path: self.0.join(path), committed: false };
            }
            let _ = fs::remove_file(self.source());
            let _ = fs::remove_dir(&self.0);
        }
    }

    fn fixture(ffmpeg: &Path, path: &Path, audio: bool) {
        let mut cmd = command(ffmpeg);
        cmd.args(["-hide_banner", "-v", "error", "-f", "lavfi", "-i", "testsrc2=s=128x72:r=30:d=1"]);
        if audio {
            cmd.args(["-f", "lavfi", "-i", "sine=r=48000:d=1.4", "-c:a", "aac"]);
        }
        let out = cmd.args(["-c:v", "libx264", "-pix_fmt", "yuv420p"]).arg(path).output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    }

    #[test]
    fn large_source_with_audio_tail_requires_a_bounded_encode() {
        let probe: Probe = serde_json::from_value(serde_json::json!({
            "streams": [
                {"index": 0, "codec_type": "video", "codec_name": "h264", "pix_fmt": "yuv420p",
                 "width": 1920, "height": 1080, "avg_frame_rate": "30/1", "r_frame_rate": "30/1",
                 "start_time": "0.000", "duration": "4864.900"},
                {"index": 1, "codec_type": "audio", "channels": 2, "start_time": "0", "duration": "4871.070"}
            ]
        }))
        .unwrap();
        let vp = plan(&probe, probe.video().unwrap(), probe.audio(), 4_680_000_000).unwrap();
        assert!(!vp.copy);
        assert_eq!((vp.origin, vp.duration, vp.tail), (0, 4_871_070_000, 6_170_000));
        let hardware = video_command(Path::new("ffmpeg"), Path::new("a.mp4"), Path::new("b.mp4"), 0, &vp, "h264_nvenc");
        let args = hardware.get_args().map(|arg| arg.to_string_lossy()).collect::<Vec<_>>().join(" ");
        assert!(args.contains("-c:v h264_nvenc -preset p4 -rc vbr"));
        assert!(args.contains("-maxrate 2266442"));
        assert!(args.contains("stop_mode=clone:stop=188"));
    }

    #[test]
    fn real_import_holds_video_for_audio_and_leaves_the_selected_mp4_intact() {
        let (Ok(ffmpeg), Ok(ffprobe)) = (find_ffmpeg(), find_ffprobe()) else {
            eprintln!("skipped import fixture: FFmpeg or FFprobe is missing");
            return;
        };
        let scratch = Scratch::new();
        let source = scratch.source();
        fixture(&ffmpeg, &source, true);
        let before = fs::read(&source).unwrap();
        let job = Job::default();
        let (project, has_audio) = import_from(&scratch.0, &source, &job, &|_, _| {}, |_| Ok(())).unwrap();
        assert!(has_audio);
        assert_eq!(fs::read(&source).unwrap(), before);
        assert_eq!(project.file_name().unwrap(), "Sample video.marz");
        let doc: serde_json::Value =
            serde_json::from_reader(File::open(project.join("project.json")).unwrap()).unwrap();
        assert_eq!(doc["source"]["origin"], "import");
        assert_eq!(doc["source"]["cursor"], "baked");
        assert_eq!(doc["edits"]["audio"]["denoise"], false);
        assert_eq!(doc["tracks"]["mic"]["offsetUs"], 0);
        assert_eq!(doc["durationUs"], 1_400_000);
        let encoded = probe(&ffprobe, &project.join(SCREEN), &job).unwrap();
        assert!(encoded.audio().is_none());
        assert_eq!(encoded.timing(encoded.video().unwrap()).duration, 1_400_000);
        assert!((134_400..=134_600).contains(&fs::metadata(project.join(MIC)).unwrap().len()));
        assert!(projects::project_row(&project, None).unwrap().imported);
        assert_eq!(fs::read_dir(&scratch.0).unwrap().count(), 2);
    }

    #[test]
    fn silent_imports_use_unique_names_and_cancelled_imports_do_not_publish() {
        let Ok(ffmpeg) = find_ffmpeg() else {
            eprintln!("skipped import fixture: FFmpeg is missing");
            return;
        };
        if find_ffprobe().is_err() {
            eprintln!("skipped import fixture: FFprobe is missing");
            return;
        }
        let scratch = Scratch::new();
        let source = scratch.source();
        fixture(&ffmpeg, &source, false);
        let cancelled = Job::default();
        let result = import_from(
            &scratch.0,
            &source,
            &cancelled,
            &|phase, _| {
                if matches!(phase, Phase::PreparingVideo) {
                    cancelled.cancel();
                }
            },
            |_| unreachable!(),
        );
        assert!(matches!(result, Err(ImportError::Cancelled)));
        assert_eq!(fs::read_dir(&scratch.0).unwrap().count(), 1);
        let (first, has_audio) = import_from(&scratch.0, &source, &Job::default(), &|_, _| {}, |_| Ok(())).unwrap();
        assert!(!has_audio);
        assert!(!first.join(MIC).exists());
        let published = RefCell::new(Vec::new());
        let (second, _) = import_from(&scratch.0, &source, &Job::default(), &|_, _| {}, |p| {
            published.borrow_mut().push(p.to_path_buf());
            Ok(())
        })
        .unwrap();
        assert_eq!(published.into_inner(), [second.clone()]);
        assert_eq!(second.file_name().unwrap(), "Sample video 2.marz");
        assert_eq!(projects::scan(&scratch.0, None).unwrap().len(), 2);
    }
}
