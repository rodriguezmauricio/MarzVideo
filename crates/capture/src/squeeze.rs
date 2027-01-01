//! "All day" voice squeeze: once a part is closed, its `mic.wav` (48 kHz mono s16, about 345 MB per
//! hour) becomes `mic.opus` (Ogg Opus, mono, 48 kbps, about 21 MB per hour of talking).
//!
//! The WAV is written while the part records, exactly as in a normal take, so the shared clock,
//! crash recovery and anything reading the growing file are unchanged. Only a closed part is
//! squeezed: encode to `mic.opus.part`, check its length against the WAV, rename, point
//! `tracks.mic.file` at it (atomic write), then delete the WAV. A crash at any step leaves a
//! project that plays: before the `project.json` write it still names `mic.wav`; after it, a leftover
//! WAV is deleted on the next run. Opus keeps the timing: the encoder delay is stored as pre-skip,
//! which FFmpeg and Chromium drop when decoding (checked by `beep_stays_on_time`).
//!
//! The computer's sound (`system.wav`, 48 kHz stereo s16, about 690 MB per hour) gets the same
//! treatment: `system.opus`, stereo, 64 kbps (VBR, so the long silent stretches cost almost nothing).

use crate::CaptureError;
use crate::ffmpeg::command;
use crate::project::write_atomic;
use serde_json::Value;
use std::fs;
use std::path::Path;
use std::process::Stdio;

pub const MIC_WAV: &str = "mic.wav";
pub const MIC_OPUS: &str = "mic.opus";
/// Opus bit rate for the voice: clear speech for content (measured on his voice, 29 Nov).
pub const OPUS_KBPS: u32 = 48;
pub const SYSTEM_WAV: &str = "system.wav";
pub const SYSTEM_OPUS: &str = "system.opus";
/// Opus bit rate for the computer's sound (stereo music and video stay clear).
pub const SYSTEM_OPUS_KBPS: u32 = 64;
/// The squeezed file may differ from the WAV by this much (Opus pads to whole 20 ms frames).
const LENGTH_SLACK_S: f64 = 0.03;

/// What `squeeze_mic` did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Squeezed {
    /// `mic.wav` became `mic.opus`.
    Done,
    /// Nothing to do: no mic track, or it already names another file.
    Skipped,
}

/// FFmpeg arguments: `wav` to Ogg Opus at `OPUS_KBPS`, mono, written to `out`.
pub fn opus_args(wav: &Path, out: &Path) -> Vec<String> {
    opus_args_for(wav, out, 1, OPUS_KBPS)
}

/// FFmpeg arguments: `wav` to Ogg Opus with `channels` at `kbps`, written to `out`.
pub fn opus_args_for(wav: &Path, out: &Path, channels: u16, kbps: u32) -> Vec<String> {
    let kbps = format!("{kbps}k");
    let ch = channels.to_string();
    let mut a: Vec<String> = ["-hide_banner", "-loglevel", "error", "-y", "-i"].iter().map(|s| s.to_string()).collect();
    a.push(wav.to_string_lossy().into_owned());
    a.extend(["-map_metadata", "-1", "-ac", &ch, "-c:a", "libopus", "-b:a", &kbps, "-vbr", "on", "-application", "audio", "-frame_duration", "20", "-f", "ogg"].iter().map(|s| s.to_string()));
    a.push(out.to_string_lossy().into_owned());
    a
}

fn duration_s(ffprobe: &Path, file: &Path) -> Result<f64, CaptureError> {
    let o = command(ffprobe)
        .args(["-v", "error", "-show_entries", "format=duration", "-of", "csv=p=0"])
        .arg(file)
        .stdin(Stdio::null())
        .output()?;
    String::from_utf8_lossy(&o.stdout)
        .trim()
        .parse::<f64>()
        .map_err(|_| CaptureError::Encoder(format!("cannot read the length of {}", file.display())))
}

/// Squeeze the closed part's voice in `dir` (see the module notes). Safe to run again on the same folder.
pub fn squeeze_mic(dir: &Path, ffmpeg: &Path, ffprobe: &Path) -> Result<Squeezed, CaptureError> {
    squeeze_track(dir, ffmpeg, ffprobe, Track { key: "mic", wav: MIC_WAV, opus: MIC_OPUS, channels: 1, kbps: OPUS_KBPS })
}

/// Squeeze the closed part's computer sound in `dir`. Safe to run again on the same folder.
pub fn squeeze_system(dir: &Path, ffmpeg: &Path, ffprobe: &Path) -> Result<Squeezed, CaptureError> {
    squeeze_track(dir, ffmpeg, ffprobe, Track { key: "system", wav: SYSTEM_WAV, opus: SYSTEM_OPUS, channels: 2, kbps: SYSTEM_OPUS_KBPS })
}

/// Squeeze every audio track of a closed "All day" part. True when nothing failed.
pub fn squeeze_all(dir: &Path, ffmpeg: &Path, ffprobe: &Path) -> bool {
    let mic = squeeze_mic(dir, ffmpeg, ffprobe).is_ok();
    let system = squeeze_system(dir, ffmpeg, ffprobe).is_ok();
    mic && system
}

/// One audio track of a project: its `tracks` key, files, and Opus settings.
#[derive(Debug, Clone, Copy)]
struct Track {
    key: &'static str,
    wav: &'static str,
    opus: &'static str,
    channels: u16,
    kbps: u32,
}

fn squeeze_track(dir: &Path, ffmpeg: &Path, ffprobe: &Path, t: Track) -> Result<Squeezed, CaptureError> {
    let text = fs::read_to_string(dir.join("project.json"))?;
    let mut doc: Value = serde_json::from_str(&text).map_err(|e| CaptureError::Encoder(format!("unreadable project.json: {e}")))?;
    let wav = dir.join(t.wav);
    let opus = dir.join(t.opus);
    match doc["tracks"][t.key]["file"].as_str() {
        Some(f) if f == t.wav => {}
        Some(f) if f == t.opus => {
            // A crash after the project.json write left the WAV behind.
            if wav.exists() && opus.exists() {
                fs::remove_file(&wav)?;
            }
            return Ok(Squeezed::Skipped);
        }
        _ => return Ok(Squeezed::Skipped),
    }
    if !wav.exists() {
        return Ok(Squeezed::Skipped);
    }
    let part = dir.join(format!("{}.part", t.opus));
    let out = command(ffmpeg).args(opus_args_for(&wav, &part, t.channels, t.kbps)).stdin(Stdio::null()).stdout(Stdio::null()).output()?;
    if !out.status.success() {
        let _ = fs::remove_file(&part);
        return Err(CaptureError::Encoder(format!("opus encode failed: {}", String::from_utf8_lossy(&out.stderr).trim())));
    }
    let (want, got) = (duration_s(ffprobe, &wav)?, duration_s(ffprobe, &part)?);
    if (want - got).abs() > LENGTH_SLACK_S {
        let _ = fs::remove_file(&part);
        return Err(CaptureError::Encoder(format!("opus length {got:.3} s does not match the {} {want:.3} s", t.key)));
    }
    fs::rename(&part, &opus)?;
    doc["tracks"][t.key]["file"] = Value::String(t.opus.into());
    let text = serde_json::to_string_pretty(&doc).map_err(std::io::Error::other)? + "\n";
    write_atomic(dir, "project.json", &text)?;
    fs::remove_file(&wav)?;
    Ok(Squeezed::Done)
}

/// True when a closed part still holds a voice or computer-sound WAV that its `project.json`
/// names: the squeeze never finished (or failed) and should be tried again.
pub fn needs_squeeze(dir: &Path) -> bool {
    let Ok(text) = fs::read_to_string(dir.join("project.json")) else { return false };
    let Ok(doc) = serde_json::from_str::<Value>(&text) else { return false };
    [("mic", MIC_WAV), ("system", SYSTEM_WAV)].iter().any(|(key, wav)| doc["tracks"][*key]["file"].as_str() == Some(*wav) && dir.join(wav).exists())
}

/// True for the folder of an "All day" part (`<stamp> All day.marz`, `... All day 2.marz`). A normal
/// take keeps `mic.wav` on purpose, so only these are ever squeezed behind the person's back.
pub fn is_all_day_part(dir: &Path) -> bool {
    let stem = dir.file_stem().and_then(|n| n.to_str()).unwrap_or("");
    stem.rsplit_once(" All day").is_some_and(|(_, rest)| rest.is_empty() || rest.trim().chars().all(|c| c.is_ascii_digit()))
}

/// Every "All day" part folder in `root` that has a finished `project.json` and still needs a squeeze.
/// Folders still being recorded have no `project.json`, so they are never listed.
pub fn pending_under(root: &Path) -> Vec<std::path::PathBuf> {
    let Ok(rd) = fs::read_dir(root) else { return Vec::new() };
    let mut v: Vec<_> = rd
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "marz") && p.is_dir() && is_all_day_part(p) && needs_squeeze(p))
        .collect();
    v.sort();
    v
}

/// Parts whose squeeze failed, waiting for the next try (the next roll, the next app start).
#[derive(Debug, Default)]
pub struct SqueezeQueue {
    pending: Vec<std::path::PathBuf>,
    /// Squeezes that worked after an earlier failure.
    pub recovered: usize,
}

impl SqueezeQueue {
    pub fn add(&mut self, dir: std::path::PathBuf) {
        if !self.pending.contains(&dir) {
            self.pending.push(dir);
        }
    }

    pub fn pending(&self) -> &[std::path::PathBuf] {
        &self.pending
    }

    /// Hand out everything waiting (the caller tries them outside any lock and `add`s the failures back).
    pub fn take_all(&mut self) -> Vec<std::path::PathBuf> {
        std::mem::take(&mut self.pending)
    }

    /// Try every waiting part with `run` (true = squeezed). Failed ones stay for next time.
    pub fn retry(&mut self, run: impl Fn(&Path) -> bool) {
        let before = self.pending.len();
        self.pending.retain(|d| !run(d));
        self.recovered += before - self.pending.len();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ffmpeg::{find_ffmpeg, find_ffprobe};
    use std::path::PathBuf;
    use std::process::Command;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("marz-squeeze-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn project(dir: &Path, mic_file: Option<&str>) {
        let mut tracks = serde_json::json!({ "screen": { "file": "screen.mp4", "offsetUs": 0 } });
        if let Some(f) = mic_file {
            tracks["mic"] = serde_json::json!({ "file": f, "offsetUs": 12400, "volume": 1, "muted": false });
        }
        let doc = serde_json::json!({ "version": 1, "id": "x", "name": "Part", "tracks": tracks, "edits": { "cuts": [] } });
        fs::write(dir.join("project.json"), serde_json::to_string_pretty(&doc).unwrap()).unwrap();
    }

    /// 3 s of 48 kHz mono s16 with a 1 kHz beep from 1.000 s to 1.100 s.
    fn beep_wav(ffmpeg: &Path, out: &Path) {
        let ok = Command::new(ffmpeg)
            .args(["-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi", "-i", "sine=f=1000:sample_rate=48000:d=0.1", "-af", "adelay=1000,apad=whole_dur=3", "-ac", "1", "-ar", "48000", "-c:a", "pcm_s16le"])
            .arg(out)
            .status()
            .unwrap();
        assert!(ok.success());
    }

    /// First sample time (s) whose level is above 2000 (the lavfi sine peaks near 4096), decoding `file` at 48 kHz.
    fn onset_s(ffmpeg: &Path, file: &Path) -> f64 {
        let o = Command::new(ffmpeg).args(["-hide_banner", "-loglevel", "error", "-i"]).arg(file).args(["-ac", "1", "-ar", "48000", "-f", "s16le", "-"]).output().unwrap();
        let i = o.stdout.as_chunks::<2>().0.iter().position(|c| i16::from_le_bytes(*c).unsigned_abs() > 2000).expect("beep found");
        i as f64 / 48_000.0
    }

    #[test]
    fn args_are_mono_opus_at_48k() {
        let a = opus_args(Path::new("mic.wav"), Path::new("mic.opus.part")).join(" ");
        assert!(a.contains("-ac 1 -c:a libopus -b:a 48k"), "{a}");
        assert!(a.ends_with("-f ogg mic.opus.part"), "{a}");
    }

    #[test]
    fn beep_stays_on_time() {
        let (Ok(ffmpeg), Ok(ffprobe)) = (find_ffmpeg(), find_ffprobe()) else {
            eprintln!("skipped beep_stays_on_time: ffmpeg or ffprobe not found");
            return;
        };
        let dir = temp_dir("beep");
        beep_wav(&ffmpeg, &dir.join(MIC_WAV));
        project(&dir, Some(MIC_WAV));
        let before = onset_s(&ffmpeg, &dir.join(MIC_WAV));
        assert_eq!(squeeze_mic(&dir, &ffmpeg, &ffprobe).unwrap(), Squeezed::Done);
        assert!(!dir.join(MIC_WAV).exists(), "the WAV is deleted");
        assert!(!dir.join("mic.opus.part").exists());
        let doc: Value = serde_json::from_str(&fs::read_to_string(dir.join("project.json")).unwrap()).unwrap();
        assert_eq!(doc["tracks"]["mic"]["file"], MIC_OPUS);
        assert_eq!(doc["tracks"]["mic"]["offsetUs"], 12400, "the rest of the track is kept");
        let after = onset_s(&ffmpeg, &dir.join(MIC_OPUS));
        assert!((after - before).abs() < 0.002, "beep moved from {before} to {after}");
        let len = duration_s(&ffprobe, &dir.join(MIC_OPUS)).unwrap();
        assert!((len - 3.0).abs() < LENGTH_SLACK_S, "length {len}");
        // A second run does nothing.
        assert_eq!(squeeze_mic(&dir, &ffmpeg, &ffprobe).unwrap(), Squeezed::Skipped);
    }

    #[test]
    fn computer_sound_is_squeezed_in_stereo() {
        let (Ok(ffmpeg), Ok(ffprobe)) = (find_ffmpeg(), find_ffprobe()) else {
            eprintln!("skipped computer_sound_is_squeezed_in_stereo: ffmpeg or ffprobe not found");
            return;
        };
        let dir = temp_dir("system");
        let ok = Command::new(&ffmpeg)
            .args(["-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi", "-i", "sine=f=440:sample_rate=48000:d=3", "-ac", "2", "-c:a", "pcm_s16le"])
            .arg(dir.join(SYSTEM_WAV))
            .status()
            .unwrap();
        assert!(ok.success());
        beep_wav(&ffmpeg, &dir.join(MIC_WAV));
        let doc = serde_json::json!({ "version": 1, "id": "x", "name": "Part", "tracks": {
            "screen": { "file": "screen.mp4", "offsetUs": 0 },
            "mic": { "file": MIC_WAV, "offsetUs": 0, "volume": 1, "muted": false },
            "system": { "file": SYSTEM_WAV, "offsetUs": 0, "volume": 1, "muted": false } }, "edits": { "cuts": [] } });
        fs::write(dir.join("project.json"), serde_json::to_string_pretty(&doc).unwrap()).unwrap();
        assert!(squeeze_all(&dir, &ffmpeg, &ffprobe));
        assert!(!dir.join(SYSTEM_WAV).exists() && !dir.join(MIC_WAV).exists());
        let doc: Value = serde_json::from_str(&fs::read_to_string(dir.join("project.json")).unwrap()).unwrap();
        assert_eq!(doc["tracks"]["system"]["file"], SYSTEM_OPUS);
        assert_eq!(doc["tracks"]["mic"]["file"], MIC_OPUS);
        let o = Command::new(&ffprobe).args(["-v", "error", "-show_entries", "stream=channels", "-of", "csv=p=0"]).arg(dir.join(SYSTEM_OPUS)).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&o.stdout).trim(), "2");
        assert_eq!(squeeze_system(&dir, &ffmpeg, &ffprobe).unwrap(), Squeezed::Skipped, "a second run does nothing");
    }

    #[test]
    fn leftover_wav_after_a_crash_is_removed() {
        let (Ok(ffmpeg), Ok(ffprobe)) = (find_ffmpeg(), find_ffprobe()) else {
            eprintln!("skipped leftover_wav_after_a_crash_is_removed: ffmpeg or ffprobe not found");
            return;
        };
        let dir = temp_dir("leftover");
        project(&dir, Some(MIC_OPUS));
        fs::write(dir.join(MIC_OPUS), b"opus").unwrap();
        fs::write(dir.join(MIC_WAV), b"wav").unwrap();
        assert_eq!(squeeze_mic(&dir, &ffmpeg, &ffprobe).unwrap(), Squeezed::Skipped);
        assert!(!dir.join(MIC_WAV).exists());
        assert!(dir.join(MIC_OPUS).exists());
    }

    #[test]
    fn no_mic_is_skipped() {
        let (Ok(ffmpeg), Ok(ffprobe)) = (find_ffmpeg(), find_ffprobe()) else {
            eprintln!("skipped no_mic_is_skipped: ffmpeg or ffprobe not found");
            return;
        };
        let dir = temp_dir("nomic");
        project(&dir, None);
        assert_eq!(squeeze_mic(&dir, &ffmpeg, &ffprobe).unwrap(), Squeezed::Skipped);
    }

    #[test]
    fn a_broken_wav_keeps_the_wav() {
        let (Ok(ffmpeg), Ok(ffprobe)) = (find_ffmpeg(), find_ffprobe()) else {
            eprintln!("skipped a_broken_wav_keeps_the_wav: ffmpeg or ffprobe not found");
            return;
        };
        let dir = temp_dir("broken");
        project(&dir, Some(MIC_WAV));
        fs::write(dir.join(MIC_WAV), b"not a wav").unwrap();
        assert!(squeeze_mic(&dir, &ffmpeg, &ffprobe).is_err());
        assert!(dir.join(MIC_WAV).exists());
        assert!(!dir.join(MIC_OPUS).exists());
        let doc: Value = serde_json::from_str(&fs::read_to_string(dir.join("project.json")).unwrap()).unwrap();
        assert_eq!(doc["tracks"]["mic"]["file"], MIC_WAV);
    }
    #[test]
    fn a_failed_squeeze_is_tried_again_and_counted_right() {
        let (Ok(ffmpeg), Ok(ffprobe)) = (find_ffmpeg(), find_ffprobe()) else {
            eprintln!("skipped a_failed_squeeze_is_tried_again_and_counted_right: ffmpeg or ffprobe not found");
            return;
        };
        let root = temp_dir("retry-root");
        let dir = root.join("2027-01-01 04.00 All day.marz");
        fs::create_dir_all(&dir).unwrap();
        beep_wav(&ffmpeg, &dir.join(MIC_WAV));
        project(&dir, Some(MIC_WAV));
        assert!(needs_squeeze(&dir));
        // First try: the encoder is missing (as when FFmpeg was busy or gone): it fails, the WAV stays.
        let mut q = SqueezeQueue::default();
        assert!(!squeeze_all(&dir, Path::new("no-such-ffmpeg"), &ffprobe));
        q.add(dir.clone());
        q.add(dir.clone());
        assert_eq!(q.pending().len(), 1, "one part is listed once");
        q.retry(|d| squeeze_all(d, Path::new("no-such-ffmpeg"), &ffprobe));
        assert_eq!((q.pending().len(), q.recovered), (1, 0), "still waiting, nothing counted as done");
        // The app starts later: the folder is found on disk and the retry works.
        assert_eq!(pending_under(&root), vec![dir.clone()]);
        q.retry(|d| squeeze_all(d, &ffmpeg, &ffprobe));
        assert_eq!((q.pending().len(), q.recovered), (0, 1));
        assert!(!needs_squeeze(&dir) && dir.join(MIC_OPUS).exists());
        assert!(pending_under(&root).is_empty());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn only_all_day_parts_are_squeezed_behind_his_back() {
        assert!(is_all_day_part(Path::new("2027-01-01 04.00 All day.marz")));
        assert!(is_all_day_part(Path::new("2027-01-01 04.00 All day 2.marz")));
        assert!(!is_all_day_part(Path::new("2027-01-01 04.00 Recording.marz")));
        assert!(!is_all_day_part(Path::new("All day planning video.marz")));
        let root = temp_dir("normal-take");
        let dir = root.join("2027-01-01 10.00 Recording.marz");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join(MIC_WAV), b"a normal take keeps its wav").unwrap();
        project(&dir, Some(MIC_WAV));
        assert!(needs_squeeze(&dir));
        assert!(pending_under(&root).is_empty(), "a normal take is never listed");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_folder_without_project_json_is_never_pending() {
        let root = temp_dir("pending-live");
        let dir = root.join("live.marz");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join(MIC_WAV), b"still being written").unwrap();
        fs::write(dir.join(".recording"), "{}").unwrap();
        assert!(pending_under(&root).is_empty());
        let _ = fs::remove_dir_all(&root);
    }
}
