//! Microphone capture with WASAPI (the spike's proven setup): shared event mode, autoconvert to
//! 48 kHz mono s16, with packet `u64QPCPosition` as the mic clock when valid. Every packet goes
//! through `MicTimeline`, which drops warm-up and paused audio and pads gaps with silence.
//!
//! The same loop records the computer's sound (`start_system`): WASAPI loopback on the default
//! output device, 48 kHz stereo s16, into `system.wav`. Loopback sends nothing while nothing
//! plays, so that file starts at the recording's t0 and every quiet stretch is padded from the
//! clock; its offset is always 0. It follows the default output device: a switch (headphones,
//! Bluetooth) or a lost device reopens loopback on the new default, the gap padded with silence.

use std::collections::VecDeque;
use std::fs::File;
use std::io::{self, BufWriter, Seek, SeekFrom, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, Ordering};
use std::sync::{mpsc, Arc};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use wasapi::{initialize_mta, AudioCaptureClient, AudioClient, BufferInfo, DeviceEnumerator, Direction, Handle, SampleType, StreamMode, WaveFormat};

use super::qpc::qpc_hns;
use super::{rec_hns, SharedClock, Warnings};
use crate::clock::RecClock;
use crate::mic_timeline::{MIC_DIAGNOSTICS_FILE, MicAction, MicTimeline, Padding, frames_to_us};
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

pub const MIC_LOST: &str = "Microphone disconnected. Recording continues without sound.";
pub const SYSTEM_LOST: &str = "Computer sound lost (no output device). Reconnecting; the gap stays silent.";
/// How often the computer-sound loop checks which output device is the default.
const DEFAULT_CHECK_HNS: i64 = 10_000_000; // 1 s
/// How often it tries to reopen loopback after the device went away.
const RECONNECT_EVERY_HNS: i64 = 10_000_000; // 1 s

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
    /// Inserted ranges in the final microphone WAV and on the recording clock.
    pub padding: Vec<Padding>,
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

#[derive(Default)]
struct PacketClock {
    // Last trustworthy QPC time and frames read since that packet started.
    anchor: Option<(i64, u64)>,
}

impl PacketClock {
    fn timestamp(&mut self, packet: &BufferInfo, frames: usize) -> Option<i64> {
        if !packet.flags.timestamp_error {
            let qpc = i64::try_from(packet.timestamp).ok()?;
            self.anchor = Some((qpc, frames as u64));
            return Some(qpc);
        }
        // A bad stamp alone cannot establish a gap or an initial offset. If a valid stamp
        // later reveals missing frames, the regular recording timeline will still pad them.
        let (qpc, elapsed_frames) = self.anchor.as_mut()?;
        let elapsed_hns = (u128::from(*elapsed_frames) * 10_000_000 / u128::from(RATE)) as i64;
        *elapsed_frames += frames as u64;
        Some(*qpc + elapsed_hns)
    }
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
    let mut packet_clock = PacketClock::default();
    let mut q: VecDeque<u8> = VecDeque::with_capacity(RATE as usize * 2);
    let mut peak = 0f32;
    let mut last_level = qpc_hns();
    let mut result = Ok(());
    // The computer's sound follows the default output device: when it changes (headphones,
    // Bluetooth, a monitor's speakers) or the device goes away, the loop reopens loopback on the
    // new default and the timeline pads the gap with silence. Only the mic ends on a loss.
    let mut reconnecting = false;
    let mut next_check = qpc_hns() + DEFAULT_CHECK_HNS;
    while !stop.load(Ordering::SeqCst) {
        if reconnecting {
            thread::sleep(std::time::Duration::from_millis(u64::from(WAIT_MS)));
            let now = qpc_hns();
            if now < next_check {
                continue;
            }
            next_check = now + RECONNECT_EVERY_HNS;
            if let Ok(o) = open_device(&source) {
                let _ = opened.client.stop_stream();
                opened = o;
                packet_clock = PacketClock::default();
                reconnecting = false;
                shared.lost.store(false, Ordering::SeqCst);
                let _ = shared.warn.send(system_back(&opened.name));
                next_check = qpc_hns() + DEFAULT_CHECK_HNS;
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
                let rec = packet_clock.timestamp(&info, frames).and_then(|time| rec_hns(&shared.clock, time));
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
        let moved = source == Source::System && now >= next_check && {
            next_check = now + DEFAULT_CHECK_HNS;
            default_render_id().is_some_and(|id| id != opened.id)
        };
        match drained {
            Ok(()) if moved => {
                if let Ok(o) = open_device(&source) {
                    let _ = opened.client.stop_stream();
                    opened = o;
                    packet_clock = PacketClock::default();
                    let _ = shared.warn.send(system_back(&opened.name));
                }
            }
            Ok(()) => {}
            Err(LoopError::Device) if source == Source::System => {
                if !stop.load(Ordering::SeqCst) {
                    shared.lost.store(true, Ordering::SeqCst);
                    shared.level.store(0f32.to_bits(), Ordering::Relaxed);
                    let _ = shared.warn.send(SYSTEM_LOST.to_string());
                    reconnecting = true;
                    next_check = qpc_hns() + RECONNECT_EVERY_HNS;
                }
            }
            Err(LoopError::Device) => {
                if !stop.load(Ordering::SeqCst) {
                    shared.lost.store(true, Ordering::SeqCst);
                    shared.level.store(0f32.to_bits(), Ordering::Relaxed);
                    let _ = shared.warn.send(MIC_LOST.to_string());
                }
                break;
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
            padding: timeline.padding(data_bytes / bpf, add, first.unwrap_or(0)),
            drift_max_us: timeline.max_drift_us(),
            drift_end_us: timeline.last_drift_us(),
        })
    }
}

/// Save recording evidence beside a normal mic WAV. Failure must not invalidate the recording.
pub(super) fn write_diagnostics(dir: &Path, report: &MicReport) -> io::Result<()> {
    let doc = serde_json::json!({
        "version": 1,
        "sampleRate": RATE,
        "frames": report.frames,
        "offsetUs": report.first_rec_us.unwrap_or(0),
        "deviceLost": report.lost,
        "padding": report.padding,
    });
    let text = serde_json::to_string(&doc).map_err(io::Error::other)?;
    crate::project::write_atomic(dir, MIC_DIAGNOSTICS_FILE, &text)
}

pub const MIC_TEST_MIN_MS: u64 = 2_000;
pub const MIC_TEST_MAX_MS: u64 = 6_000;
const QUIET_DBFS: f64 = -45.0;
const NEAR_FULL_SCALE: u16 = 32_760;

pub struct MicTest {
    pub device_name: String,
    pub wav: Vec<u8>,
    pub duration_us: i64,
    pub peak_dbfs: Option<f64>,
    pub rms_dbfs: Option<f64>,
    pub quiet: bool,
    pub clipped_samples: usize,
    pub device_lost: bool,
    pub padding: Vec<Padding>,
}

/// The sample never touches disk. Large or late packets cannot grow the buffer beyond the
/// requested duration. The capture loop still tracks the original clock and padded intervals.
struct TestPcm {
    wav: Vec<u8>,
    limit: usize,
}

impl TestPcm {
    fn new(duration_ms: u64) -> Self {
        let header = WAV_HEADER_BYTES as usize;
        let limit = header + (u64::from(RATE) * duration_ms / 1_000 * 2) as usize;
        let mut wav = Vec::with_capacity(limit);
        wav.resize(header, 0);
        Self { wav, limit }
    }
}

impl Write for TestPcm {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        let n = data.len().min(self.limit - self.wav.len());
        self.wav.extend_from_slice(&data[..n]);
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> { Ok(()) }
}

fn dbfs(amplitude: f64) -> Option<f64> {
    (amplitude > 0.0).then(|| 20.0 * (amplitude / 32_768.0).log10())
}

fn test_levels(pcm: &[u8], padding: &[Padding]) -> (Option<f64>, Option<f64>, usize) {
    let mut peak = 0u16;
    let mut squared = 0.0;
    let mut count = 0usize;
    let mut clipped = 0usize;
    let mut spans = padding.iter().peekable();
    for (frame, sample) in pcm.as_chunks::<2>().0.iter().enumerate() {
        let frame = frame as u64;
        while spans.peek().is_some_and(|s| s.end_frame <= frame) { spans.next(); }
        if spans.peek().is_some_and(|s| s.start_frame <= frame) { continue; }
        let amplitude = i16::from_le_bytes(*sample).unsigned_abs();
        peak = peak.max(amplitude);
        squared += f64::from(amplitude).powi(2);
        count += 1;
        clipped += usize::from(amplitude >= NEAR_FULL_SCALE);
    }
    let rms = if count == 0 { None } else { dbfs((squared / count as f64).sqrt()) };
    (dbfs(f64::from(peak)), rms, clipped)
}

/// Capture only the chosen microphone using the regular WASAPI and recording-clock path.
pub fn test(device_id: Option<&str>, duration_ms: u64, cancel: &AtomicBool) -> Result<Option<MicTest>, CaptureError> {
    if !(MIC_TEST_MIN_MS..=MIC_TEST_MAX_MS).contains(&duration_ms) {
        return Err(CaptureError::User("The microphone test must be between two and six seconds.".into()));
    }
    if cancel.load(Ordering::Acquire) { return Ok(None); }
    let (warn, _ignored) = mpsc::channel();
    let shared = MicShared::new(super::new_clock(), warn);
    let pcm = TestPcm::new(duration_ms);
    let (device_name, stop, handle) = spawn(Source::Mic(device_id.map(str::to_string)), pcm, shared.clone())?;
    let t0 = qpc_hns();
    let begin = Instant::now();
    *shared.clock.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(RecClock::new(t0));
    let target = Duration::from_millis(duration_ms);
    while !cancel.load(Ordering::Acquire) && !shared.lost.load(Ordering::Acquire) {
        let remaining = target.saturating_sub(begin.elapsed());
        if remaining.is_zero() { break; }
        thread::sleep(remaining.min(Duration::from_millis(20)));
    }
    let reached_us = ((qpc_hns() - t0) / 10).clamp(0, duration_ms as i64 * 1_000);
    stop.store(true, Ordering::SeqCst);
    let result = handle.join().map_err(|_| CaptureError::Device("the microphone test thread panicked".into()))?;
    if cancel.load(Ordering::Acquire) { return Ok(None); }
    let MicOutput { wav: TestPcm { mut wav, .. }, mut timeline } = result?;
    let file_us = (reached_us - timeline.first_rec_us().unwrap_or(0)).max(0);
    let frames = (file_us as u64 * u64::from(RATE)) / 1_000_000;
    let tail = timeline.finish(file_us);
    let padding = timeline.padding(frames, tail, 0);
    let header = WAV_HEADER_BYTES as usize;
    let bytes = frames as usize * 2;
    wav.resize(header + bytes, 0);
    write_wav_header(&mut &mut wav[..header], 1, bytes as u32)?;
    let (peak_dbfs, rms_dbfs, clipped_samples) = test_levels(&wav[header..], &padding);
    Ok(Some(MicTest {
        device_name,
        wav,
        duration_us: frames_to_us(frames, RATE),
        peak_dbfs,
        rms_dbfs,
        quiet: peak_dbfs.is_none_or(|peak| peak < QUIET_DBFS),
        clipped_samples,
        device_lost: shared.lost.load(Ordering::Acquire),
        padding,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clock::RecClock;

    #[test]
    fn test_levels_count_near_clipping_and_ignore_inserted_silence() {
        use crate::mic_timeline::PaddingKind;
        let pcm: Vec<_> = [i16::MIN, 0, 0, 32_759, 32_760].into_iter().flat_map(i16::to_le_bytes).collect();
        let gaps = [Padding::from_frames(1, 3, PaddingKind::Gap, RATE, 0)];
        let (peak, rms, clipped) = test_levels(&pcm, &gaps);
        assert_eq!(peak, Some(0.0));
        assert!(rms.unwrap() > -0.003);
        assert_eq!(clipped, 2);
        assert_eq!(test_levels(&[0; 8], &[]), (None, None, 0));
    }

    #[test]
    fn test_wav_buffer_respects_the_requested_limit() {
        let mut wav = TestPcm::new(MIC_TEST_MIN_MS);
        let block = [123; 4096];
        for _ in 0..100 { wav.write_all(&block).unwrap(); }
        assert_eq!(wav.wav.len(), WAV_HEADER_BYTES as usize + RATE as usize * 4);
    }

    const MS: i64 = 10_000;
    const PACKET_FRAMES: usize = RATE as usize / 100;
    const WRITE: MicAction = MicAction::Write { silence_before: 0 };

    fn packet_hns(clock: &mut PacketClock, ms: i64, bad_timestamp: bool, discontinuity: bool) -> Option<i64> {
        let packet = BufferInfo {
            flags: wasapi::BufferFlags { timestamp_error: bad_timestamp, data_discontinuity: discontinuity, silent: false },
            index: 0,
            timestamp: (ms * MS) as u64,
        };
        clock.timestamp(&packet, PACKET_FRAMES)
    }

    #[test]
    fn bad_timestamps_keep_contiguous_audio_in_sync() {
        let mut clock = PacketClock::default();
        let mut timeline = MicTimeline::new(RATE);
        for (ms, suspect) in [(0, false), (10, false), (40, true), (0, true), (40, false), (50, false)] {
            let qpc = packet_hns(&mut clock, ms, suspect, false);
            assert_eq!(timeline.packet(qpc, PACKET_FRAMES), WRITE);
        }
        assert_eq!(timeline.padded_us(), 0);
        assert_eq!(timeline.last_drift_us(), 0);
    }

    #[test]
    fn trusted_timestamps_still_reveal_missing_audio() {
        let mut clock = PacketClock::default();
        let mut timeline = MicTimeline::new(RATE);
        let first = packet_hns(&mut clock, 0, false, false);
        assert_eq!(timeline.packet(first, PACKET_FRAMES), WRITE);
        let suspect = packet_hns(&mut clock, 500, true, true);
        assert_eq!(timeline.packet(suspect, PACKET_FRAMES), WRITE);
        let next = packet_hns(&mut clock, 40, false, false);
        assert_eq!(timeline.packet(next, PACKET_FRAMES), MicAction::Write { silence_before: 960 });
        assert_eq!(timeline.padded_us(), 20_000);
        assert_eq!(timeline.last_drift_us(), 0);
    }

    #[test]
    fn inferred_qpc_respects_start_and_pause_times() {
        let mut clock = PacketClock::default();
        let mut recording = RecClock::new(50 * MS);
        let mut timeline = MicTimeline::new(RATE);
        let first = packet_hns(&mut clock, 8_000, true, false).and_then(|qpc| recording.rec_hns(qpc));
        assert_eq!(timeline.packet(first, PACKET_FRAMES), MicAction::Drop);
        assert_eq!(timeline.first_rec_us(), None);
        let warmup = packet_hns(&mut clock, 45, false, false).and_then(|qpc| recording.rec_hns(qpc));
        assert_eq!(timeline.packet(warmup, PACKET_FRAMES), MicAction::Drop);
        let live = packet_hns(&mut clock, 0, true, false).and_then(|qpc| recording.rec_hns(qpc));
        assert_eq!(timeline.packet(live, PACKET_FRAMES), WRITE);
        assert_eq!(timeline.first_rec_us(), Some(5_000));
        recording.pause(60 * MS);
        let paused = packet_hns(&mut clock, 55, true, false).and_then(|qpc| recording.rec_hns(qpc));
        assert_eq!(timeline.packet(paused, PACKET_FRAMES), MicAction::Drop);
        recording.resume(90 * MS);
        let resumed = packet_hns(&mut clock, 95, false, false).and_then(|qpc| recording.rec_hns(qpc));
        assert_eq!(timeline.packet(resumed, PACKET_FRAMES), WRITE);
        assert_eq!(timeline.padded_us(), 0);
    }

    #[test]
    fn loopback_lead_requires_a_trusted_timestamp() {
        let mut clock = PacketClock::default();
        let mut timeline = MicTimeline::from_zero(RATE);
        let first = packet_hns(&mut clock, 7_000, true, false);
        assert_eq!(timeline.packet(first, PACKET_FRAMES), MicAction::Drop);
        let trusted = packet_hns(&mut clock, 1_000, false, false);
        assert_eq!(timeline.packet(trusted, PACKET_FRAMES), MicAction::Write { silence_before: 48_000 });
        assert_eq!(timeline.first_rec_us(), Some(0));
        let suspect = packet_hns(&mut clock, 7_000, true, false);
        assert_eq!(timeline.packet(suspect, PACKET_FRAMES), WRITE);
    }
}
