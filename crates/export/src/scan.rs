//! Screen scan: what changed on the screen track and where, as numbers only. FFmpeg decodes
//! `screen.mp4` to a small gray picture a few times a second; for each pair of pictures this reports
//! the grid cells whose pixels changed. No frame, pixel or text ever leaves this module: the AI
//! pass reads only the cell numbers (`packages/autoedit/src/screen.ts` turns them into moments).

use crate::tools::command;
use serde::{Deserialize, Serialize};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::UNIX_EPOCH;

pub const COLS: usize = 32;
pub const ROWS: usize = 18;
/// Analysis size: 12 x 12 pixel cells.
const W: usize = 384;
const H: usize = 216;
/// Samples per second.
pub const FPS: u32 = 2;
/// Cells that changed less than this (mean absolute difference, 0..255) are not reported.
const REPORT_MIN: u32 = 3;
const CACHE_VERSION: u32 = 1;
pub const CACHE_REL: &str = "cache/screen-scan.json";

/// `[cell index (row * COLS + col), mean change 0..255]` for the changed cells.
pub type Active = Vec<(u32, u8)>;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Sample {
    pub t_us: i64,
    pub active: Active,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Scan {
    pub cols: usize,
    pub rows: usize,
    pub step_us: i64,
    pub samples: Vec<Sample>,
}

/// FFmpeg arguments that write `fps` gray `W x H` pictures per second to stdout, raw.
pub fn scan_args(video: &Path, fps: u32) -> Vec<String> {
    let mut a: Vec<String> = ["-hide_banner", "-loglevel", "error", "-an", "-sn", "-i"].iter().map(|s| s.to_string()).collect();
    a.push(video.to_string_lossy().into_owned());
    a.extend(["-vf", &format!("fps={fps},scale={W}:{H}:flags=area,format=gray"), "-f", "rawvideo", "-pix_fmt", "gray", "-"].iter().map(|s| s.to_string()));
    a
}

/// The cells whose mean absolute difference between two pictures is at least `REPORT_MIN`.
pub fn diff_cells(prev: &[u8], cur: &[u8]) -> Active {
    let cw = W / COLS;
    let ch = H / ROWS;
    let mut out = Vec::new();
    for r in 0..ROWS {
        for c in 0..COLS {
            let mut sum: u32 = 0;
            for y in r * ch..(r + 1) * ch {
                let row = y * W;
                for x in c * cw..(c + 1) * cw {
                    sum += (prev[row + x] as i32 - cur[row + x] as i32).unsigned_abs();
                }
            }
            let mean = sum / (cw * ch) as u32;
            if mean >= REPORT_MIN {
                out.push(((r * COLS + c) as u32, mean.min(255) as u8));
            }
        }
    }
    out
}

/// Reads the raw gray pictures from `reader` and returns one sample per picture after the first.
/// `t_us` is the picture's time from the start of the video.
pub fn scan_frames(mut reader: impl Read, fps: u32) -> Result<Scan, String> {
    let mut prev = vec![0u8; W * H];
    let mut cur = vec![0u8; W * H];
    let mut have_prev = false;
    let mut samples = Vec::new();
    let mut i: i64 = 0;
    loop {
        match reader.read_exact(&mut cur) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(e) => return Err(format!("could not read the pictures: {e}")),
        }
        if have_prev {
            let active = diff_cells(&prev, &cur);
            samples.push(Sample { t_us: i * 1_000_000 / fps as i64, active });
        }
        std::mem::swap(&mut prev, &mut cur);
        have_prev = true;
        i += 1;
    }
    Ok(Scan { cols: COLS, rows: ROWS, step_us: 1_000_000 / fps as i64, samples })
}

/// Scan a video with FFmpeg.
pub fn scan_video(ffmpeg: &Path, video: &Path) -> Result<Scan, String> {
    let mut child = command(ffmpeg)
        .args(scan_args(video, FPS))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("could not run ffmpeg: {e}"))?;
    let stdout = child.stdout.take().ok_or("ffmpeg gave no output")?;
    let scan = scan_frames(std::io::BufReader::with_capacity(1 << 20, stdout), FPS);
    let mut err = String::new();
    if let Some(mut e) = child.stderr.take() {
        let _ = e.read_to_string(&mut err);
    }
    let status = child.wait().map_err(|e| e.to_string())?;
    if !status.success() {
        return Err(format!("the screen scan failed: {}", err.trim()));
    }
    scan
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Stamp {
    version: u32,
    bytes: u64,
    modified_ms: u64,
}

fn stamp_of(video: &Path) -> std::io::Result<Stamp> {
    let meta = std::fs::metadata(video)?;
    let modified_ms = meta.modified()?.duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0);
    Ok(Stamp { version: CACHE_VERSION, bytes: meta.len(), modified_ms })
}

#[derive(Serialize, Deserialize)]
struct Cached {
    stamp: Stamp,
    scan: Scan,
}

/// The screen file to read: `file` in the project, or its 720p proxy when the raw file was moved to
/// the archive.
pub fn screen_path(project_dir: &Path, file: &str) -> Option<PathBuf> {
    let raw = project_dir.join(file);
    if raw.is_file() {
        return Some(raw);
    }
    let name = Path::new(file).file_name()?;
    let proxy = project_dir.join("proxies").join(name);
    proxy.is_file().then_some(proxy)
}

/// The scan of `project_dir/<file>`, from `cache/screen-scan.json` when it still matches the video.
pub fn ensure_scan(ffmpeg: &Path, project_dir: &Path, file: &str) -> Result<Scan, String> {
    let video = screen_path(project_dir, file).ok_or_else(|| format!("{file} is missing"))?;
    let stamp = stamp_of(&video).map_err(|e| e.to_string())?;
    let cache = project_dir.join(CACHE_REL);
    if let Some(c) = std::fs::read_to_string(&cache).ok().and_then(|t| serde_json::from_str::<Cached>(&t).ok()) {
        if c.stamp == stamp {
            return Ok(c.scan);
        }
    }
    let scan = scan_video(ffmpeg, &video)?;
    if let Some(dir) = cache.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(text) = serde_json::to_string(&Cached { stamp, scan: scan.clone() }) {
        let _ = std::fs::write(&cache, text);
    }
    Ok(scan)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::find_ffmpeg;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("marz-scan-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn gray(v: u8) -> Vec<u8> {
        vec![v; W * H]
    }

    #[test]
    fn identical_pictures_report_no_cell() {
        assert!(diff_cells(&gray(10), &gray(10)).is_empty());
    }

    #[test]
    fn a_changed_block_reports_exactly_its_cells() {
        let a = gray(0);
        let mut b = gray(0);
        // cells col 4..=5, row 2..=3 (12 px cells)
        for y in 2 * 12..4 * 12 {
            for x in 4 * 12..6 * 12 {
                b[y * W + x] = 200;
            }
        }
        let d = diff_cells(&a, &b);
        let mut idx: Vec<u32> = d.iter().map(|(i, _)| *i).collect();
        idx.sort();
        assert_eq!(idx, vec![2 * 32 + 4, 2 * 32 + 5, 3 * 32 + 4, 3 * 32 + 5]);
        assert!(d.iter().all(|(_, v)| *v == 200));
    }

    #[test]
    fn one_small_cursor_sized_change_stays_in_its_cell() {
        let a = gray(0);
        let mut b = gray(0);
        for y in 30..34 {
            for x in 100..103 {
                b[y * W + x] = 255;
            }
        }
        let d = diff_cells(&a, &b);
        assert_eq!(d.len(), 1);
        assert_eq!(d[0].0, (30 / 12 * 32 + 100 / 12) as u32);
    }

    #[test]
    fn frames_become_timed_samples_after_the_first() {
        let mut raw = gray(0);
        raw.extend(gray(0));
        raw.extend(gray(255));
        let scan = scan_frames(&raw[..], 2).unwrap();
        assert_eq!((scan.cols, scan.rows, scan.step_us), (32, 18, 500_000));
        assert_eq!(scan.samples.len(), 2);
        assert_eq!(scan.samples[0], Sample { t_us: 500_000, active: vec![] });
        assert_eq!(scan.samples[1].t_us, 1_000_000);
        assert_eq!(scan.samples[1].active.len(), COLS * ROWS);
    }

    #[test]
    fn args_ask_for_small_raw_gray_pictures() {
        let a = scan_args(Path::new("p/screen.mp4"), 2).join(" ");
        assert!(a.contains("fps=2,scale=384:216"), "{a}");
        assert!(a.contains("-f rawvideo -pix_fmt gray -"), "{a}");
    }

    #[test]
    fn serializes_for_the_editor() {
        let s = Scan { cols: 32, rows: 18, step_us: 500_000, samples: vec![Sample { t_us: 500_000, active: vec![(3, 40)] }] };
        assert_eq!(serde_json::to_string(&s).unwrap(), r#"{"cols":32,"rows":18,"stepUs":500000,"samples":[{"tUs":500000,"active":[[3,40]]}]}"#);
    }

    /// A real FFmpeg run on a generated clip: a white box appears bottom-right at 2 s and goes at 4 s.
    #[test]
    fn a_real_clip_shows_the_box_appearing_and_going() {
        let Ok(ffmpeg) = find_ffmpeg() else { return };
        let dir = temp_dir("clip");
        let clip = dir.join("screen.mp4");
        let status = command(&ffmpeg)
            .args(["-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi", "-i", "color=c=black:s=640x360:d=6:r=10", "-vf", "drawbox=x=400:y=220:w=180:h=100:color=white:t=fill:enable='between(t,2,4)'", "-pix_fmt", "yuv420p"])
            .arg(&clip)
            .status()
            .unwrap();
        assert!(status.success());
        let scan = ensure_scan(&ffmpeg, &dir, "screen.mp4").unwrap();
        let busy: Vec<&Sample> = scan.samples.iter().filter(|s| s.active.len() >= 3).collect();
        assert!(busy.len() >= 2, "{busy:?}");
        let first = busy[0];
        assert!((1_500_000..=2_500_000).contains(&first.t_us), "{}", first.t_us);
        // The cells are bottom-right: col 20..=29 of 32, row 11..=16 of 18.
        for (i, _) in &first.active {
            let (r, c) = (*i as usize / COLS, *i as usize % COLS);
            assert!(c >= 19 && c <= 30 && r >= 11 && r <= 17, "cell {r},{c}");
        }
        // The second run reads the cache and gives the same answer.
        assert!(dir.join(CACHE_REL).is_file());
        assert_eq!(ensure_scan(&ffmpeg, &dir, "screen.mp4").unwrap(), scan);
        // A missing file is an error, and the proxy is used when the raw file is gone.
        assert!(ensure_scan(&ffmpeg, &dir, "nope.mp4").is_err());
        std::fs::create_dir_all(dir.join("proxies")).unwrap();
        std::fs::rename(&clip, dir.join("proxies/screen.mp4")).unwrap();
        assert_eq!(screen_path(&dir, "screen.mp4"), Some(dir.join("proxies/screen.mp4")));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
