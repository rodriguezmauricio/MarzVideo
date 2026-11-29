//! FFmpeg sidecar for the screen track: lookup, encoder probe, argument builder and the piped encoder.

use crate::CaptureError;
use crate::slots::FrameSink;
use std::collections::VecDeque;
use std::ffi::OsStr;
use std::io::{self, BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Stdio};
use std::thread::JoinHandle;

const STDERR_LINES: usize = 20;

// The lookup and the no-console `command` helper live in marz-export (one copy, shared with the
// exporter). The wrappers keep this module's `CaptureError` signatures for every caller.
pub use marz_export::tools::command;

impl From<marz_export::tools::ToolNotFound> for CaptureError {
    fn from(_: marz_export::tools::ToolNotFound) -> Self {
        CaptureError::NoFfmpeg
    }
}

/// Look up `ffmpeg`: `MARZ_FFMPEG`, then beside the running exe, then PATH.
pub fn find_ffmpeg() -> Result<PathBuf, CaptureError> {
    Ok(marz_export::tools::find_ffmpeg()?)
}

/// Look up `ffprobe` with the same rules (`MARZ_FFPROBE` override).
pub fn find_ffprobe() -> Result<PathBuf, CaptureError> {
    Ok(marz_export::tools::find_ffprobe()?)
}

/// `find_ffmpeg` with its three inputs passed in, so tests need not touch the process environment.
pub fn find_ffmpeg_in(env_override: Option<&OsStr>, exe_dir: Option<&Path>, path_var: Option<&OsStr>) -> Result<PathBuf, CaptureError> {
    Ok(marz_export::tools::find_ffmpeg_in(env_override, exe_dir, path_var)?)
}

/// First of the hardware H.264 encoders that encodes one 256 x 256 BGRA frame, else `libx264`.
pub fn probe_encoder(ffmpeg: &Path) -> String {
    for enc in ["h264_nvenc", "h264_amf", "h264_qsv"] {
        let ok = command(ffmpeg)
            .args(["-hide_banner", "-loglevel", "error", "-f", "lavfi", "-i", "color=c=black:s=256x256:r=30,format=bgra", "-frames:v", "1", "-c:v", enc, "-f", "null", "-"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        if ok {
            return enc.to_string();
        }
    }
    "libx264".to_string()
}

/// FFmpeg arguments: raw BGRA frames on `pipe:0`, constant frame rate, no B-frames (the first frame
/// is presented at 0), fragmented MP4 so a crash leaves a playable file.
pub fn screen_args(encoder: &str, w: u32, h: u32, fps: u32, out: &Path) -> Vec<String> {
    let size = format!("{w}x{h}");
    let fps_s = fps.to_string();
    let mut args: Vec<String> = ["-hide_banner", "-loglevel", "warning", "-y", "-f", "rawvideo", "-pix_fmt", "bgra", "-s", &size, "-r", &fps_s, "-i", "pipe:0"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    let enc_args: Vec<&str> = match encoder {
        "h264_nvenc" => vec!["-c:v", "h264_nvenc", "-preset", "p4", "-rc", "vbr", "-cq", "23", "-b:v", "0"],
        "libx264" => vec!["-c:v", "libx264", "-preset", "veryfast", "-crf", "23", "-pix_fmt", "yuv420p"],
        other => vec!["-c:v", other],
    };
    args.extend(enc_args.iter().map(|s| s.to_string()));
    args.extend(
        // `-bf 0`: no B-frames, so frame 0 is presented at 0. With B-frames the first pts is the reorder
        // delay (50 ms with nvenc at 60 fps) and preview and export would show the picture that late.
        ["-bf", "0", "-g", &fps_s, "-fps_mode", "cfr", "-r", &fps_s, "-movflags", "frag_keyframe+empty_moov+default_base_moof", &out.to_string_lossy()]
            .iter()
            .map(|s| s.to_string()),
    );
    args
}

/// "All day" frame rate: a life log, not a tutorial.
pub const ALL_DAY_FPS: u32 = 10;
/// "All day" pictures fit inside this box (text stays readable, about 75 MB per hour).
pub const ALL_DAY_MAX: (u32, u32) = (1280, 720);
/// Seconds between keyframes in "All day" files (a crash or a seek never needs more than this).
pub const ALL_DAY_KEYFRAME_SECS: u32 = 5;

/// The "All day" picture size for a capture of `w` x `h`: fit inside `ALL_DAY_MAX` keeping the
/// shape, never larger than the capture, both sides even (4:2:0 encoders need that), at least 2.
pub fn all_day_size(w: u32, h: u32) -> (u32, u32) {
    let (mw, mh) = ALL_DAY_MAX;
    let k = (f64::from(mw) / f64::from(w.max(1))).min(f64::from(mh) / f64::from(h.max(1))).min(1.0);
    let even = |v: f64| ((v / 2.0).floor() as u32 * 2).max(2);
    (even(f64::from(w) * k), even(f64::from(h) * k))
}

/// FFmpeg arguments for an "All day" screen track: the same raw BGRA pipe as `screen_args`, scaled
/// down to `all_day_size`, quality 28 (measured 29 Nov: H.264 NVENC beat HEVC NVENC on size at equal
/// quality on this content), a keyframe every `ALL_DAY_KEYFRAME_SECS`. Still no B-frames, constant
/// frame rate and fragmented MP4, so the editor, the sync rules and crash recovery stay the same.
pub fn all_day_screen_args(encoder: &str, w: u32, h: u32, fps: u32, out: &Path) -> Vec<String> {
    let size = format!("{w}x{h}");
    let fps_s = fps.to_string();
    let gop = (fps * ALL_DAY_KEYFRAME_SECS).max(1).to_string();
    let mut args: Vec<String> = ["-hide_banner", "-loglevel", "warning", "-y", "-f", "rawvideo", "-pix_fmt", "bgra", "-s", &size, "-r", &fps_s, "-i", "pipe:0"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    let (ow, oh) = all_day_size(w, h);
    if (ow, oh) != (w, h) {
        args.extend(["-vf".to_string(), format!("scale={ow}:{oh}:flags=lanczos")]);
    }
    let enc_args: Vec<&str> = match encoder {
        "h264_nvenc" => vec!["-c:v", "h264_nvenc", "-preset", "p5", "-tune", "hq", "-rc", "vbr", "-cq", "28", "-b:v", "0"],
        "libx264" => vec!["-c:v", "libx264", "-preset", "veryfast", "-crf", "28", "-pix_fmt", "yuv420p"],
        other => vec!["-c:v", other],
    };
    args.extend(enc_args.iter().map(|s| s.to_string()));
    args.extend(
        ["-bf", "0", "-g", &gop, "-fps_mode", "cfr", "-r", &fps_s, "-movflags", "frag_keyframe+empty_moov+default_base_moof", &out.to_string_lossy()]
            .iter()
            .map(|s| s.to_string()),
    );
    args
}

/// FFmpeg arguments for the camera track: raw NV12 frames on `pipe:0` (the camera's own format, no
/// conversion), otherwise as `screen_args`: constant frame rate, no B-frames, fragmented MP4.
pub fn camera_args(encoder: &str, w: u32, h: u32, fps: u32, out: &Path) -> Vec<String> {
    let mut args = screen_args(encoder, w, h, fps, out);
    if let Some(i) = args.iter().position(|a| a == "bgra") {
        args[i] = "nv12".into();
    }
    args
}

/// A running FFmpeg process fed raw frames through its stdin.
pub struct ScreenEncoder {
    child: Child,
    stdin: Option<ChildStdin>,
    stderr: Option<JoinHandle<VecDeque<String>>>,
}

impl ScreenEncoder {
    pub fn spawn(ffmpeg: &Path, args: &[String]) -> Result<Self, CaptureError> {
        let mut child = command(ffmpeg).args(args).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::piped()).spawn()?;
        let stdin = child.stdin.take();
        // Drain stderr on its own thread so the pipe never fills and stalls FFmpeg; keep the tail.
        let stderr = child.stderr.take().map(|pipe| {
            std::thread::spawn(move || {
                let mut ring = VecDeque::with_capacity(STDERR_LINES);
                for line in BufReader::new(pipe).lines().map_while(Result::ok) {
                    if ring.len() == STDERR_LINES {
                        ring.pop_front();
                    }
                    ring.push_back(line);
                }
                ring
            })
        });
        Ok(Self { child, stdin, stderr })
    }

    /// The FFmpeg process id (for CPU measurements).
    pub fn id(&self) -> u32 {
        self.child.id()
    }

    /// Close stdin, wait for FFmpeg to finish the file, and map a non-zero exit to `Encoder`.
    pub fn finish(mut self) -> Result<(), CaptureError> {
        drop(self.stdin.take());
        let status = self.child.wait()?;
        let lines = self.stderr.take().and_then(|h| h.join().ok()).unwrap_or_default();
        if status.success() {
            Ok(())
        } else {
            let tail = lines.into_iter().collect::<Vec<_>>().join("\n");
            Err(CaptureError::Encoder(format!("ffmpeg exited with {status}: {tail}")))
        }
    }
}

impl FrameSink for ScreenEncoder {
    fn write(&mut self, frame: &[u8]) -> io::Result<()> {
        match self.stdin.as_mut() {
            Some(stdin) => stdin.write_all(frame),
            None => Err(io::Error::new(io::ErrorKind::BrokenPipe, "encoder stdin is closed")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};
    use std::process::Command;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("marz-ffmpeg-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn args_contain_fragmented_flags() {
        let args = screen_args("h264_nvenc", 1920, 1080, 30, Path::new("out.mp4"));
        let joined = args.join(" ");
        assert!(joined.contains("-movflags frag_keyframe+empty_moov+default_base_moof"), "{joined}");
        assert!(joined.contains("-f rawvideo -pix_fmt bgra -s 1920x1080 -r 30 -i pipe:0"), "{joined}");
        assert_eq!(args.last().unwrap(), "out.mp4");
        assert!(!joined.contains("yuv420p"), "hardware encoders take BGRA: {joined}");
    }

    #[test]
    fn camera_args_take_nv12() {
        let args = camera_args("h264_nvenc", 1280, 720, 30, Path::new("camera.mp4"));
        let joined = args.join(" ");
        assert!(joined.contains("-f rawvideo -pix_fmt nv12 -s 1280x720 -r 30 -i pipe:0"), "{joined}");
        assert!(joined.contains("-bf 0"), "{joined}");
        assert!(joined.contains("-movflags frag_keyframe+empty_moov+default_base_moof"), "{joined}");
        assert!(!joined.contains("bgra"), "{joined}");
        assert_eq!(args.last().unwrap(), "camera.mp4");
        let x264 = camera_args("libx264", 64, 64, 30, Path::new("c.mp4")).join(" ");
        assert!(x264.contains("-pix_fmt nv12") && x264.contains("-pix_fmt yuv420p"), "{x264}");
    }

    #[test]
    fn all_day_size_fits_720p_and_stays_even() {
        assert_eq!(all_day_size(1920, 1080), (1280, 720));
        assert_eq!(all_day_size(2560, 1440), (1280, 720));
        assert_eq!(all_day_size(1920, 1200), (1152, 720)); // 16:10 keeps its shape
        assert_eq!(all_day_size(3440, 1440), (1280, 534)); // ultrawide
        assert_eq!(all_day_size(1280, 720), (1280, 720));
        assert_eq!(all_day_size(801, 601), (800, 600)); // small region: no upscale, made even
        assert_eq!(all_day_size(1, 1), (2, 2));
    }

    #[test]
    fn all_day_args_scale_and_space_keyframes() {
        let joined = all_day_screen_args("h264_nvenc", 1920, 1080, 10, Path::new("screen.mp4")).join(" ");
        assert!(joined.contains("-f rawvideo -pix_fmt bgra -s 1920x1080 -r 10 -i pipe:0"), "{joined}");
        assert!(joined.contains("-vf scale=1280:720:flags=lanczos"), "{joined}");
        assert!(joined.contains("-c:v h264_nvenc -preset p5 -tune hq -rc vbr -cq 28 -b:v 0"), "{joined}");
        assert!(joined.contains("-bf 0 -g 50 -fps_mode cfr -r 10"), "{joined}");
        assert!(joined.contains("-movflags frag_keyframe+empty_moov+default_base_moof"), "{joined}");
        let small = all_day_screen_args("libx264", 800, 600, 10, Path::new("s.mp4")).join(" ");
        assert!(!small.contains("scale="), "no scale when the capture already fits: {small}");
        assert!(small.contains("-crf 28 -pix_fmt yuv420p"), "{small}");
    }

    /// An "All day" file is 720p, starts at 0 with no B-frames and has a keyframe every 5 s.
    #[test]
    fn all_day_encodes_small_with_spaced_keyframes() {
        let (Ok(ffmpeg), Ok(ffprobe)) = (find_ffmpeg(), find_ffprobe()) else {
            eprintln!("skipped all_day_encodes_small_with_spaced_keyframes: ffmpeg or ffprobe not found");
            return;
        };
        let dir = temp_dir("allday");
        let out = dir.join("screen.mp4");
        let enc = probe_encoder(&ffmpeg);
        let (w, h) = (1920u32, 1080u32);
        let mut e = ScreenEncoder::spawn(&ffmpeg, &all_day_screen_args(&enc, w, h, 10, &out)).unwrap();
        for i in 0..120u32 {
            e.write(&vec![(i % 200) as u8; (w * h * 4) as usize]).unwrap();
        }
        e.finish().unwrap();
        let o = Command::new(&ffprobe)
            .args(["-v", "error", "-select_streams", "v:0", "-show_entries", "stream=width,height", "-of", "csv=p=0"])
            .arg(&out)
            .output()
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&o.stdout).trim(), "1280,720", "{enc}");
        let o = Command::new(&ffprobe)
            .args(["-v", "error", "-select_streams", "v:0", "-show_frames", "-show_entries", "frame=key_frame,pts_time,pict_type", "-of", "csv=p=0"])
            .arg(&out)
            .output()
            .unwrap();
        let rows: Vec<String> = String::from_utf8_lossy(&o.stdout).lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect();
        assert_eq!(rows.len(), 120, "{enc}");
        let keys: Vec<usize> = rows.iter().enumerate().filter(|(_, r)| r.starts_with("1,")).map(|(i, _)| i).collect();
        assert_eq!(keys, vec![0, 50, 100], "{enc}: {keys:?}");
        assert!(!rows.iter().any(|r| r.contains(",B")), "{enc}: B-frames");
        assert!(rows[0].contains(",0.000000"), "{enc}: {}", rows[0]);
    }

    #[test]
    fn libx264_gets_yuv420p() {
        let args = screen_args("libx264", 64, 64, 30, Path::new("out.mp4"));
        let joined = args.join(" ");
        assert!(joined.contains("-c:v libx264 -preset veryfast"), "{joined}");
        assert!(joined.contains("-pix_fmt yuv420p"), "{joined}");
    }

    #[test]
    fn encodes_ten_frames() {
        let Ok(ffmpeg) = find_ffmpeg() else {
            eprintln!("skipped encodes_ten_frames: ffmpeg not found");
            return;
        };
        let Ok(ffprobe) = find_ffprobe() else {
            eprintln!("skipped encodes_ten_frames: ffprobe not found");
            return;
        };
        let dir = temp_dir("encode");
        let out = dir.join("out.mp4");
        let args = screen_args("libx264", 64, 64, 30, &out);
        let mut enc = ScreenEncoder::spawn(&ffmpeg, &args).unwrap();
        let frame = vec![128u8; 64 * 64 * 4];
        for _ in 0..10 {
            enc.write(&frame).unwrap();
        }
        enc.finish().unwrap();
        let probe = Command::new(&ffprobe)
            .args(["-v", "error", "-count_frames", "-select_streams", "v:0", "-show_entries", "stream=nb_read_frames", "-of", "csv=p=0"])
            .arg(&out)
            .output()
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&probe.stdout).trim(), "10");
    }

    /// Encode `n` grey frames with `encoder`, then the first frame's pts_time and every pict_type.
    fn first_pts_and_types(ffmpeg: &Path, ffprobe: &Path, encoder: &str, tag: &str) -> (String, Vec<String>) {
        let dir = temp_dir(tag);
        let out = dir.join("out.mp4");
        let args = screen_args(encoder, 256, 256, 60, &out);
        let mut enc = ScreenEncoder::spawn(ffmpeg, &args).unwrap();
        for i in 0..30u8 {
            enc.write(&vec![i.wrapping_mul(8); 256 * 256 * 4]).unwrap();
        }
        enc.finish().unwrap();
        let probe = |entries: &str| {
            let o = Command::new(ffprobe).args(["-v", "error", "-select_streams", "v:0", "-show_frames", "-show_entries", entries, "-of", "csv=p=0"]).arg(&out).output().unwrap();
            String::from_utf8_lossy(&o.stdout).lines().map(|l| l.split(',').next().unwrap_or("").trim().to_string()).filter(|l| !l.is_empty()).collect::<Vec<_>>()
        };
        let pts = probe("frame=pts_time");
        let types = probe("frame=pict_type");
        assert_eq!(types.len(), 30, "{encoder}: {types:?}");
        (pts[0].clone(), types)
    }

    /// Frame 0 is the frame captured at `screen.offsetUs`, so it must be presented at 0 (no B-frame
    /// delay), for every encoder this machine has. Preview and export map source time on that.
    #[test]
    fn first_frame_is_at_zero_without_b_frames() {
        let (Ok(ffmpeg), Ok(ffprobe)) = (find_ffmpeg(), find_ffprobe()) else {
            eprintln!("skipped first_frame_is_at_zero_without_b_frames: ffmpeg or ffprobe not found");
            return;
        };
        let mut encoders = vec!["libx264".to_string()];
        let hw = probe_encoder(&ffmpeg);
        if hw != "libx264" {
            encoders.push(hw);
        }
        for enc in encoders {
            let (pts, types) = first_pts_and_types(&ffmpeg, &ffprobe, &enc, &format!("bf-{enc}"));
            assert_eq!(pts.parse::<f64>().unwrap(), 0.0, "{enc}: first pts {pts}");
            assert!(!types.iter().any(|t| t == "B"), "{enc}: B-frames {types:?}");
        }
    }

    #[test]
    fn failing_encoder_reports_stderr() {
        let Ok(ffmpeg) = find_ffmpeg() else {
            eprintln!("skipped failing_encoder_reports_stderr: ffmpeg not found");
            return;
        };
        let dir = temp_dir("fail");
        let out = dir.join("no-such-dir").join("out.mp4");
        let args = screen_args("libx264", 64, 64, 30, &out);
        let mut enc = ScreenEncoder::spawn(&ffmpeg, &args).unwrap();
        let frame = vec![0u8; 64 * 64 * 4];
        let _ = enc.write(&frame);
        match enc.finish() {
            Err(CaptureError::Encoder(msg)) => assert!(!msg.is_empty()),
            other => panic!("expected Encoder error, got {other:?}"),
        }
    }

    #[test]
    fn probe_encoder_returns_a_known_encoder() {
        let Ok(ffmpeg) = find_ffmpeg() else {
            eprintln!("skipped probe_encoder: ffmpeg not found");
            return;
        };
        let enc = probe_encoder(&ffmpeg);
        assert!(["h264_nvenc", "h264_amf", "h264_qsv", "libx264"].contains(&enc.as_str()), "{enc}");
    }
}
