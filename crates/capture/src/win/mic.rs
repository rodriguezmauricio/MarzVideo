//! Microphone capture with WASAPI (the spike's proven setup): shared event mode, autoconvert to
//! 48 kHz mono s16, packet `u64QPCPosition` as the mic clock. Every packet goes through
//! `MicTimeline`, which drops warm-up and paused audio and pads gaps with silence.
//!
//! The same loop records the computer's sound (`start_system`): WASAPI loopback on the default
//! output device, 48 kHz stereo s16, into `system.wav`. Loopback sends nothing while nothing
//! plays, so that file starts at the recording's t0 and every quiet stretch is padded from the
//! clock; its offset is always 0. It follows the default output device: a switch (headphones,
//! Bluetooth) or a lost device reopens loopback on the new default, the gap padded with silence.
//! The mic does the same (`crate::reconnect`): a lost mic is tried again every second (then every
//! 5 s) for as long as the recording lasts; "Windows default" also follows the default mic.

use std::collections::VecDeque;
use std::fs::File;
use std::io::{self, BufWriter, Seek, SeekFrom, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, Ordering};
use std::sync::{mpsc, Arc};
use std::thread::{self, JoinHandle};

use wasapi::{initialize_mta, AudioCaptureClient, AudioClient, DeviceEnumerator, Direction, Handle, SampleType, StreamMode, WaveFormat};

use super::qpc::qpc_hns;
use super::{rec_hns, SharedClock, Warnings};
use crate::mic_timeline::{MicAction, MicTimeline};
use crate::reconnect::{follows_default, Reconnect};
use crate::CaptureError;

pub const RATE: u32 = 48_000;
const BITS: u16 = 16;
const WAV_HEADER_BYTES: u64 = 44;
/// Loopback buffer: events can stop while nothing plays, and the loop then polls every
/// `WAIT_MS`, so the buffer must hold more than that.
const LOOPBACK_BUFFER_HNS: i64 = 2_000_000; // 200 ms
/// How often the meter level is published.
const LEVEL_EVERY_HNS: i64 = 500_000; // 50 ms
/// Event wait, so a stop is seen quickly even if the device goes quiet.
const WAIT_MS: u32 = 100;

pub const MIC_LOST: &str = "Microphone disconnected. Reconnecting; the gap stays silent.";
pub const MIC_BACK: &str = "Microphone is back.";
pub const SYSTEM_LOST: &str = "Computer sound lost (no output device). Reconnecting; the gap stays silent.";
/// How often the computer-sound loop checks which output device is the default.
const DEFAULT_CHECK_HNS: i64 = 10_000_000; // 1 s

/// Sentence once the computer sound is recording again, on `device`.
pub fn system_back(device: &str) -> String {
    if device.is_empty() { "Computer sound recording again.".to_string() } else { format!("Computer sound now from {device}.") }
}

/// What a capture thread records.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Source {
    /// A microphone (None: the default one), mono.
    Mic(Option<String>),
    /// The default output device through loopback, stereo, starting at t0.
    System,
}

impl Source {
    fn channels(&self) -> u16 {
        match self {
            Source::Mic(_) => 1,
            Source::System => 2,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MicDevice {
    /// WASAPI endpoint id; pass to `start`.
    pub id: String,
    pub name: String,
    pub default: bool,
}

/// Active capture devices. Runs on its own thread so the caller's COM mode (STA in a UI) does not
/// matter. Empty on any error.
pub fn list_mics() -> Vec<MicDevice> {
    thread::spawn(|| -> Result<Vec<MicDevice>, wasapi::WasapiError> {
        let _ = initialize_mta();
        let en = DeviceEnumerator::new()?;
        let default_id = en.get_default_device(Direction::Capture).and_then(|d| d.get_id()).ok();
        let mut out = Vec::new();
        for dev in &en.get_device_collection(Direction::Capture)? {
            let Ok(dev) = dev else { continue };
            let Ok(id) = dev.get_id() else { continue };
            let name = dev.get_friendlyname().unwrap_or_else(|_| "Microphone".to_string());
            out.push(MicDevice { default: default_id.as_deref() == Some(id.as_str()), id, name });
        }
        Ok(out)
    })
    .join()
    .ok()
    .and_then(Result::ok)
    .unwrap_or_default()
}

/// Shared between the session and the mic thread. See the `win` module docs.
pub struct MicShared {
    pub clock: SharedClock,
    /// Set on the first packet, before t0 too.
    pub warm: AtomicBool,
    /// When set, zeros are written in place of the audio (the timeline keeps running).
    pub muted: AtomicBool,
    /// Peak level 0..1 of the last 50 ms, as `f32` bits. 0 while muted.
    level: AtomicU32,
    /// Set when the device was lost; the thread has ended.
    pub lost: AtomicBool,
    /// Recording time (us) of the first sample written; `i64::MIN` until a packet arrives after t0.
    first_rec_us: AtomicI64,
    /// Test hook: the thread treats the device as lost at its next wake-up (`--simulate-mic-loss-at`).
    simulate_loss: AtomicBool,
    pub warn: Warnings,
}

impl MicShared {
    pub fn new(clock: SharedClock, warn: Warnings) -> Arc<Self> {
        Arc::new(Self {
            clock,
            warm: AtomicBool::new(false),
            muted: AtomicBool::new(false),
            level: AtomicU32::new(0f32.to_bits()),
            lost: AtomicBool::new(false),
            first_rec_us: AtomicI64::new(i64::MIN),
            simulate_loss: AtomicBool::new(false),
            warn,
        })
    }

    pub fn is_warm(&self) -> bool {
        self.warm.load(Ordering::SeqCst)
    }

    pub fn set_muted(&self, muted: bool) {
        self.muted.store(muted, Ordering::SeqCst);
    }

    /// Recording time of the first sample (`tracks.mic.offsetUs`), once a packet arrived after t0.
    pub fn first_rec_us(&self) -> Option<i64> {
        match self.first_rec_us.load(Ordering::SeqCst) {
            i64::MIN => None,
            us => Some(us),
        }
    }

    /// Make the thread take the device-lost path (warning, clean stop, padding at stop) as if
    /// the mic was unplugged. For tests: a real unplug cannot be scripted.
    pub fn simulate_loss(&self) {
        self.simulate_loss.store(true, Ordering::SeqCst);
    }

    /// Peak level 0..1 for the meter, refreshed every 50 ms.
    pub fn level(&self) -> f32 {
        f32::from_bits(self.level.load(Ordering::Relaxed))
    }
}

/// What the thread hands back to `MicHandle::stop`.
struct MicOutput<W> {
    wav: W,
    timeline: MicTimeline,
}

pub struct MicHandle {
    pub device_name: String,
    channels: u16,
    shared: Arc<MicShared>,
    stop: Arc<AtomicBool>,
    thread: JoinHandle<Result<MicOutput<BufWriter<File>>, CaptureError>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MicReport {
    pub device_name: String,
    /// Recording time of the first sample: `tracks.mic.offsetUs`. None if no audio arrived after t0
    /// (the file is then all silence from 0).
    pub first_rec_us: Option<i64>,
    /// Silence inserted for gaps while recording.
    pub gap_padded_us: i64,
    /// Silence appended at stop to reach the duration (large after a device loss).
    pub end_padded_us: i64,
    /// Samples in the final file.
    pub frames: u64,
    pub lost: bool,
    /// Largest gap between the device clock and the samples written, after padding.
    pub drift_max_us: i64,
    /// The same gap at the last packet (signed).
    pub drift_end_us: i64,
}

/// Write the 44-byte PCM WAV header for 48 kHz s16 with `channels`.
fn write_wav_header(f: &mut impl Write, channels: u16, data_bytes: u32) -> io::Result<()> {
    let block = channels * BITS / 8;
    f.write_all(b"RIFF")?;
    f.write_all(&(36 + data_bytes).to_le_bytes())?;
    f.write_all(b"WAVEfmt ")?;
    f.write_all(&16u32.to_le_bytes())?;
    f.write_all(&1u16.to_le_bytes())?; // PCM
    f.write_all(&channels.to_le_bytes())?;
    f.write_all(&RATE.to_le_bytes())?;
    f.write_all(&(RATE * u32::from(block)).to_le_bytes())?;
    f.write_all(&block.to_le_bytes())?;
    f.write_all(&BITS.to_le_bytes())?;
    f.write_all(b"data")?;
    f.write_all(&data_bytes.to_le_bytes())?;
    Ok(())
}

fn write_silence(w: &mut impl Write, frames: u64, bytes_per_frame: u64) -> io::Result<()> {
    const ZEROS: [u8; 4096] = [0; 4096];
    let mut left = frames * bytes_per_frame;
    while left > 0 {
        let n = left.min(ZEROS.len() as u64) as usize;
        w.write_all(&ZEROS[..n])?;
        left -= n as u64;
    }
    Ok(())
}

/// Start capturing `device_id` (None = the default mic) into a new WAV at `wav_path`. Returns once
/// the stream runs, or the device error.
pub fn start(device_id: Option<&str>, wav_path: &Path, shared: Arc<MicShared>) -> Result<MicHandle, CaptureError> {
    start_source(Source::Mic(device_id.map(str::to_string)), wav_path, shared)
}

/// Start recording the computer's sound (loopback on the default output device) into a new WAV
/// at `wav_path`. The file starts at t0 (offset 0). Returns once the stream runs.
pub fn start_system(wav_path: &Path, shared: Arc<MicShared>) -> Result<MicHandle, CaptureError> {
    start_source(Source::System, wav_path, shared)
}

fn start_source(source: Source, wav_path: &Path, shared: Arc<MicShared>) -> Result<MicHandle, CaptureError> {
    let channels = source.channels();
    let mut file = File::create(wav_path)?;
    write_wav_header(&mut file, channels, 0)?;
    let (device_name, stop, thread) = spawn(source, BufWriter::new(file), shared.clone())?;
    Ok(MicHandle { device_name, channels, shared, stop, thread })
}

/// Spawn the mic thread writing into `wav` and wait until the stream runs.
#[allow(clippy::type_complexity)]
fn spawn<W: Write + Send + 'static>(
    source: Source,
    wav: W,
    shared: Arc<MicShared>,
) -> Result<(String, Arc<AtomicBool>, JoinHandle<Result<MicOutput<W>, CaptureError>>), CaptureError> {
    let name = if source == Source::System { "marz-system-audio" } else { "marz-mic" };
    let stop = Arc::new(AtomicBool::new(false));
    let (ready_tx, ready_rx) = mpsc::channel::<Result<String, CaptureError>>();
    let thread = {
        let stop = stop.clone();
        thread::Builder::new()
            .name(name.into())
            .spawn(move || mic_thread(source, wav, shared, stop, ready_tx))?
    };
    match ready_rx.recv() {
        Ok(Ok(device_name)) => Ok((device_name, stop, thread)),
        Ok(Err(e)) => {
            let _ = thread.join();
            Err(e)
        }
        Err(_) => {
            let _ = thread.join();
            Err(CaptureError::Device("the microphone thread ended during setup".into()))
        }
    }
}

/// A mic opened for the setup meter only: the same capture loop, nothing written, the clock never
/// set (so every packet is dropped after its peak is measured).
pub struct MeterHandle {
    pub device_name: String,
    shared: Arc<MicShared>,
    stop: Arc<AtomicBool>,
    thread: JoinHandle<Result<MicOutput<io::Sink>, CaptureError>>,
}

/// Open `device_id` (None = the default mic) in shared mode for the level meter, without recording.
pub fn start_meter(device_id: Option<&str>) -> Result<MeterHandle, CaptureError> {
    let (warn, _ignored) = mpsc::channel();
    let shared = MicShared::new(super::new_clock(), warn);
    let (device_name, stop, thread) = spawn(Source::Mic(device_id.map(str::to_string)), io::sink(), shared.clone())?;
    Ok(MeterHandle { device_name, shared, stop, thread })
}

impl MeterHandle {
    /// Peak level 0..1 of the last 50 ms.
    pub fn level(&self) -> f32 {
        self.shared.level()
    }

    /// True once the device was lost (the meter then stays at 0).
    pub fn lost(&self) -> bool {
        self.shared.lost.load(Ordering::SeqCst)
    }

    /// Stop the stream and join the thread.
    pub fn stop(self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = self.thread.join();
    }
}

/// An open WASAPI capture stream and the device it reads.
struct Opened {
    name: String,
    /// Endpoint id, to notice when the default output device changes.
    id: String,
    client: AudioClient,
    ev: Handle,
    cap: AudioCaptureClient,
}

/// Open `source` in shared event mode at 48 kHz s16 and start it. COM must be up on this thread.
fn open_device(source: &Source) -> Result<Opened, CaptureError> {
    let what_dev = if *source == Source::System { "computer sound" } else { "microphone" };
    let dev_err = |what: &str, e: wasapi::WasapiError| CaptureError::Device(format!("{what_dev} {what}: {e}"));
    let channels = source.channels();
    let en = DeviceEnumerator::new().map_err(|e| dev_err("enumeration failed", e))?;
    let dev = match source {
        Source::Mic(Some(id)) => en.get_device(id),
        Source::Mic(None) => en.get_default_device(Direction::Capture),
        Source::System => en.get_default_device(Direction::Render),
    }
    .map_err(|e| dev_err("not found", e))?;
    let name = dev.get_friendlyname().unwrap_or_default();
    let id = dev.get_id().unwrap_or_default();
    let mut client = dev.get_iaudioclient().map_err(|e| dev_err("could not open", e))?;
    let fmt = WaveFormat::new(BITS as usize, BITS as usize, SampleType::Int, RATE as usize, channels as usize, None);
    let (_def, min) = client.get_device_period().map_err(|e| dev_err("period", e))?;
    // A render device opened for capture is loopback (shared mode only).
    let buffer = if *source == Source::System { LOOPBACK_BUFFER_HNS.max(min) } else { min };
    client
        .initialize_client(&fmt, Direction::Capture, StreamMode::EventsShared { autoconvert: true, buffer_duration_hns: buffer }, None)
        .map_err(|e| dev_err("could not start", e))?;
    let ev = client.set_get_eventhandle().map_err(|e| dev_err("event", e))?;
    let cap = client.get_audiocaptureclient().map_err(|e| dev_err("capture client", e))?;
    client.start_stream().map_err(|e| dev_err("could not start", e))?;
    Ok(Opened { name, id, client, ev, cap })
}

/// The current default output device's endpoint id, if Windows has one.
fn default_render_id() -> Option<String> {
    DeviceEnumerator::new().ok()?.get_default_device(Direction::Render).ok()?.get_id().ok()
}

/// The current default microphone's endpoint id, if Windows has one.
fn default_capture_id() -> Option<String> {
    DeviceEnumerator::new().ok()?.get_default_device(Direction::Capture).ok()?.get_id().ok()
}

fn what_source(source: &Source) -> &'static str {
    if *source == Source::System { "computer sound" } else { "microphone" }
}

enum LoopError {
    Device,
    Io(io::Error),
}

fn mic_thread<W: Write>(
    source: Source,
    mut wav: W,
    shared: Arc<MicShared>,
    stop: Arc<AtomicBool>,
    ready: mpsc::Sender<Result<String, CaptureError>>,
) -> Result<MicOutput<W>, CaptureError> {
    let channels = source.channels();
    let bytes_per_frame = u64::from(channels * BITS / 8);
    let _ = initialize_mta();
    let mut opened = match open_device(&source) {
        Ok(v) => v,
        Err(e) => {
            let _ = ready.send(Err(CaptureError::Device(e.to_string())));
            return Err(e);
        }
    };
    let _ = ready.send(Ok(opened.name.clone()));

    let mut timeline = if source == Source::System { MicTimeline::from_zero(RATE) } else { MicTimeline::new(RATE) };
    let mut q: VecDeque<u8> = VecDeque::with_capacity(RATE as usize * 2);
    let mut peak = 0f32;
    let mut last_level = qpc_hns();
    let mut result = Ok(());
    // Both sources follow their device: when it goes away, or Windows moves the default one
    // (headphones, Bluetooth, a headset plugged in), the loop reopens it and the timeline pads the
    // gap with silence. A mic picked by name stays on that mic; "Windows default" follows the default.
    let mut rc = Reconnect::default();
    let ms = || qpc_hns() / 10_000;
    let mut next_check = qpc_hns() + DEFAULT_CHECK_HNS;
    while !stop.load(Ordering::SeqCst) {
        if rc.is_lost() {
            thread::sleep(std::time::Duration::from_millis(u64::from(WAIT_MS)));
            if !rc.due(ms() as u64) {
                continue;
            }
            match open_device(&source) {
                Ok(o) => {
                    let _ = opened.client.stop_stream();
                    opened = o;
                    let gone = rc.back(ms() as u64);
                    shared.lost.store(false, Ordering::SeqCst);
                    crate::log::event("audio", &format!("{} back after {} ms", what_source(&source), gone));
                    let _ = shared.warn.send(if source == Source::System { system_back(&opened.name) } else { MIC_BACK.to_string() });
                    next_check = qpc_hns() + DEFAULT_CHECK_HNS;
                }
                Err(_) => rc.failed(ms() as u64),
            }
            continue;
        }
        let _ = opened.ev.wait_for_event(WAIT_MS); // a timeout still polls, so a lost device is noticed
        let cap = &opened.cap;
        let drained = (|| -> Result<(), LoopError> {
            if shared.simulate_loss.swap(false, Ordering::SeqCst) {
                return Err(LoopError::Device);
            }
            loop {
                match cap.get_next_packet_size().map_err(|_| LoopError::Device)? {
                    Some(0) | None => return Ok(()),
                    Some(_) => {}
                }
                q.clear();
                let info = cap.read_from_device_to_deque(&mut q).map_err(|_| LoopError::Device)?;
                let frames = q.len() / bytes_per_frame as usize;
                if frames == 0 {
                    return Ok(());
                }
                shared.warm.store(true, Ordering::SeqCst);
                let pcm = q.make_contiguous();
                let muted = shared.muted.load(Ordering::Relaxed);
                if !muted {
                    for s in pcm.as_chunks::<2>().0 {
                        let v = f32::from(i16::from_le_bytes(*s)).abs() / 32768.0;
                        peak = peak.max(v);
                    }
                }
                let rec = rec_hns(&shared.clock, info.timestamp as i64);
                if let MicAction::Write { silence_before } = timeline.packet(rec, frames) {
                    if let Some(first) = timeline.first_rec_us() {
                        shared.first_rec_us.store(first, Ordering::SeqCst);
                    }
                    write_silence(&mut wav, silence_before, bytes_per_frame).map_err(LoopError::Io)?;
                    if muted {
                        write_silence(&mut wav, frames as u64, bytes_per_frame).map_err(LoopError::Io)?;
                    } else {
                        wav.write_all(pcm).map_err(LoopError::Io)?;
                    }
                }
            }
        })();
        let now = qpc_hns();
        if now - last_level >= LEVEL_EVERY_HNS {
            let level = if shared.muted.load(Ordering::Relaxed) { 0.0 } else { peak.min(1.0) };
            shared.level.store(level.to_bits(), Ordering::Relaxed);
            peak = 0.0;
            last_level = now;
        }
        // Loopback keeps reading the old device after Windows switches the default one, and
        // then records silence with no error. Look every second and move to the new default.
        let moved = now >= next_check && {
            next_check = now + DEFAULT_CHECK_HNS;
            match &source {
                Source::System => default_render_id().is_some_and(|id| id != opened.id),
                Source::Mic(picked) => follows_default(picked.as_deref(), &opened.id, default_capture_id().as_deref()),
            }
        };
        match drained {
            Ok(()) if moved => {
                if let Ok(o) = open_device(&source) {
                    let _ = opened.client.stop_stream();
                    opened = o;
                    crate::log::event("audio", &format!("{} moved to {}", what_source(&source), opened.name));
                    let _ = shared.warn.send(if source == Source::System { system_back(&opened.name) } else { format!("Microphone now: {}.", opened.name) });
                }
            }
            Ok(()) => {}
            Err(LoopError::Device) => {
                if !stop.load(Ordering::SeqCst) {
                    shared.lost.store(true, Ordering::SeqCst);
                    shared.level.store(0f32.to_bits(), Ordering::Relaxed);
                    crate::log::event("audio", &format!("{} lost; reconnecting", what_source(&source)));
                    let _ = shared.warn.send(if source == Source::System { SYSTEM_LOST.to_string() } else { MIC_LOST.to_string() });
                    rc.lost(ms() as u64);
                }
            }
            Err(LoopError::Io(e)) => {
                result = Err(CaptureError::Io(e));
                break;
            }
        }
    }
    let _ = opened.client.stop_stream();
    result.map(|()| MicOutput { wav, timeline })
}

impl MicHandle {
    /// Stop the stream, then pad the file with silence (or cut it) so it ends at `duration_us`
    /// on the recording clock, and patch the WAV header.
    pub fn stop(self, duration_us: i64) -> Result<MicReport, CaptureError> {
        self.stop.store(true, Ordering::SeqCst);
        let MicOutput { mut wav, mut timeline } = self
            .thread
            .join()
            .map_err(|_| CaptureError::Device("the microphone thread panicked".into()))??;
        let first = timeline.first_rec_us();
        // The file starts at the first sample, so its target length is measured from there.
        let file_us = duration_us - first.unwrap_or(0);
        let add = timeline.finish(file_us);
        let bpf = u64::from(self.channels * BITS / 8);
        write_silence(&mut wav, add, bpf)?;
        let excess = timeline.excess_frames(file_us);
        let mut file = wav.into_inner().map_err(|e| CaptureError::Io(e.into_error()))?;
        let data_bytes = file.metadata()?.len().saturating_sub(WAV_HEADER_BYTES).saturating_sub(excess * bpf);
        let data_bytes = (data_bytes.min(u64::from(u32::MAX - 36)) / bpf) * bpf;
        file.set_len(WAV_HEADER_BYTES + data_bytes)?;
        file.seek(SeekFrom::Start(0))?;
        write_wav_header(&mut file, self.channels, data_bytes as u32)?;
        file.sync_all()?;
        Ok(MicReport {
            device_name: self.device_name,
            first_rec_us: first,
            gap_padded_us: timeline.padded_us(),
            end_padded_us: (u128::from(add) * 1_000_000 / u128::from(RATE)) as i64,
            frames: data_bytes / bpf,
            lost: self.shared.lost.load(Ordering::SeqCst),
            drift_max_us: timeline.max_drift_us(),
            drift_end_us: timeline.last_drift_us(),
        })
    }
}
