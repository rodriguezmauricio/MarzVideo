//! Record more (docs/superpowers/specs/2026-11-30-record-more-design.md): a project made of parts.
//!
//! A part after the first is a normal take folder inside the project, `parts/N.marz`. `prepare`
//! adopts the parts that are not in `project.json` yet (recovering a killed one first), works out
//! where each part lands on the project's time, and makes the joined copies in `cache/joined/`
//! (screen, camera, mic, computer sound) that every reader of `tracks` plays and exports. Raw files
//! of every part are only read.

use crate::project::write_atomic;
use crate::recover::{needs_recovery, recover};
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;

pub const PARTS_DIR: &str = "parts";
pub const JOINED_DIR: &str = "cache/joined";
const STAMP: &str = "stamp.json";
const CAMERA_FPS: i64 = 30;
const RATE: i64 = 48_000;

/// What `prepare` did.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Prepared {
    /// Where the first part adopted now starts showing (its first screen frame), for the playhead.
    pub new_part_us: Option<i64>,
    /// The project has more than one part.
    pub has_parts: bool,
}

/// A part as `prepare` works with it.
#[derive(Debug, Clone, PartialEq)]
pub struct Part {
    /// "" or "parts/N.marz".
    pub dir: String,
    pub duration_us: i64,
    pub source: Value,
    /// The part's own tracks, files relative to its folder.
    pub tracks: Value,
    /// Any other fields of the entry (`liveImported`, newer fields), kept as they are.
    pub extra: serde_json::Map<String, Value>,
}

impl Part {
    fn track(&self, name: &str) -> Option<(&str, i64)> {
        let t = self.tracks.get(name)?;
        Some((t.get("file")?.as_str()?, t.get("offsetUs").and_then(Value::as_i64).unwrap_or(0)))
    }
    fn screen_offset(&self) -> i64 {
        self.track("screen").map_or(0, |t| t.1)
    }
    fn fps(&self) -> u32 {
        self.source.get("fps").and_then(Value::as_f64).map_or(60, |f| f.round().max(1.0) as u32)
    }
}

/// The part numbers in `parts/` (folders `N.marz`, N from 2), in order.
pub fn part_numbers(root: &Path) -> Vec<u32> {
    let mut out: Vec<u32> = fs::read_dir(root.join(PARTS_DIR))
        .map(|rd| {
            rd.filter_map(Result::ok)
                .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
                .filter_map(|e| e.file_name().to_str()?.strip_suffix(".marz")?.parse::<u32>().ok())
                .filter(|n| (2..=9999).contains(n))
                .collect()
        })
        .unwrap_or_default();
    out.sort_unstable();
    out
}

/// The number the next part records under (one more than the highest, at least 2).
pub fn next_part_number(root: &Path) -> u32 {
    part_numbers(root).last().map_or(2, |n| n + 1)
}

pub fn part_dir_name(n: u32) -> String {
    format!("{PARTS_DIR}/{n}.marz")
}

/// Where each part starts on the project's time, where its picture starts, and the total.
/// `screen_lens[i]` is part i's screen file length. Part i's first frame follows part i-1's last
/// one in the joined screen, which starts at part 1's screen offset.
#[derive(Debug, Clone, PartialEq)]
pub struct Times {
    /// Where each part's own time 0 lands (shift for its events and words).
    pub start_us: Vec<i64>,
    /// Where each part's stretch begins (0 for part 1, its first frame after that).
    pub from_us: Vec<i64>,
    pub total_us: i64,
}

pub fn times(offsets: &[i64], screen_lens: &[i64], durations: &[i64]) -> Times {
    let o1 = offsets.first().copied().unwrap_or(0);
    let mut start_us = Vec::new();
    let mut from_us = Vec::new();
    let mut media = 0i64;
    for (i, (&o, &len)) in offsets.iter().zip(screen_lens).enumerate() {
        let first_frame = o1 + media;
        start_us.push(if i == 0 { 0 } else { first_frame - o });
        from_us.push(if i == 0 { 0 } else { first_frame });
        media += len;
    }
    let total_us = match (start_us.last(), durations.last()) {
        (Some(s), Some(d)) => (s + d).max(o1 + media),
        _ => 0,
    };
    Times { start_us, from_us, total_us }
}

/// Frames (or samples) of a stretch at `rate` per second, counted on the project clock so pieces
/// never drift: round(end) - round(start).
pub fn count_at(from_us: i64, to_us: i64, rate: i64) -> i64 {
    let at = |us: i64| ((us as i128 * rate as i128 + 500_000) / 1_000_000) as i64;
    (at(to_us) - at(from_us)).max(0)
}

/// Length of a constant frame rate video: first to last frame plus one frame, rounded once.
pub fn video_len_us(ffprobe: &Path, file: &Path, fps: u32) -> Result<i64, String> {
    let out = crate::ffmpeg::command(ffprobe)
        .args(["-v", "error", "-show_entries", "packet=pts_time", "-select_streams", "v:0", "-of", "csv=p=0"])
        .arg(file)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("could not run ffprobe: {e}"))?;
    let (first, last) = String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| l.trim().trim_end_matches(',').parse::<f64>().ok())
        .fold(None, |m: Option<(f64, f64)>, t| Some(m.map_or((t, t), |(a, b)| (a.min(t), b.max(t)))))
        .ok_or_else(|| format!("{} has no readable frames", file.display()))?;
    // An older file with B-frames presents its first frame late: the length runs from that frame.
    // Constant frame rate: a whole number of frames (ffprobe prints rounded times).
    let fps = f64::from(fps.max(1));
    let frames = ((last - first) * fps).round() + 1.0;
    Ok((frames * 1e6 / fps).round() as i64)
}

fn read_json(path: &Path) -> Result<Value, String> {
    let text = fs::read_to_string(path).map_err(|e| format!("could not read {}: {e}", path.display()))?;
    serde_json::from_str(&text).map_err(|e| format!("{} is not valid JSON: {e}", path.display()))
}

fn part_from_entry(v: &Value) -> Option<Part> {
    let o = v.as_object()?;
    let dir = o.get("dir")?.as_str()?.to_string();
    let mut extra = o.clone();
    for k in ["dir", "startUs", "durationUs", "source", "tracks"] {
        extra.remove(k);
    }
    Some(Part { dir, duration_us: o.get("durationUs")?.as_i64()?, source: o.get("source")?.clone(), tracks: o.get("tracks")?.clone(), extra })
}

fn part_from_take(dir: &str, doc: &Value) -> Result<Part, String> {
    let get = |k: &str| doc.get(k).cloned().ok_or_else(|| format!("{dir}/project.json has no {k}"));
    let duration_us = doc.get("durationUs").and_then(Value::as_i64).ok_or_else(|| format!("{dir}/project.json has no length"))?;
    Ok(Part { dir: dir.to_string(), duration_us, source: get("source")?, tracks: get("tracks")?, extra: Default::default() })
}

fn abs(root: &Path, part: &Part, file: &str) -> PathBuf {
    if part.dir.is_empty() { root.join(file) } else { root.join(&part.dir).join(file) }
}

/// Size and modified time of a file, for the stamp.
fn file_stamp(path: &Path) -> Value {
    let m = fs::metadata(path).ok();
    let t = m.as_ref().and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_millis() as u64);
    json!([m.map_or(0, |m| m.len()), t])
}

/// Adopt new parts and make the joined copies when anything changed. Nothing to do for a project
/// with one part and no `parts/` folder.
pub fn prepare(root: &Path, ffmpeg: &Path, ffprobe: &Path) -> Result<Prepared, String> {
    // FFmpeg's concat lists resolve their entries against the list's own folder: absolute paths only.
    let root = &std::path::absolute(root).map_err(|e| e.to_string())?;
    let mut doc = read_json(&root.join("project.json"))?;
    let mut parts: Vec<Part> = match doc.get("parts").and_then(Value::as_array) {
        Some(list) => list.iter().filter_map(part_from_entry).collect(),
        None => Vec::new(),
    };
    if parts.is_empty() {
        if part_numbers(root).is_empty() {
            return Ok(Prepared::default());
        }
        parts.push(part_from_take("", &doc)?);
    }
    // Adopt: every parts/N.marz not in the list, a killed one recovered first.
    let mut adopted: Vec<(usize, Value)> = Vec::new();
    for n in part_numbers(root) {
        let rel = part_dir_name(n);
        if parts.iter().any(|p| p.dir == rel) {
            continue;
        }
        let dir = root.join(&rel);
        // A part that cannot be read (killed before its first frame, a start that failed) is left
        // out; the project still opens. It is tried again on the next open.
        if needs_recovery(&dir) && recover(&dir, ffprobe).is_err() {
            continue;
        }
        let Ok(take) = read_json(&dir.join("project.json")) else { continue };
        let Ok(mut part) = part_from_take(&rel, &take) else { continue };
        let readable = part.track("screen").is_some_and(|(f, _)| video_len_us(ffprobe, &abs(root, &part, f), part.fps()).is_ok());
        if !readable {
            continue;
        }
        part.extra.insert("liveImported".into(), Value::Bool(false));
        parts.push(part);
        adopted.push((parts.len() - 1, take));
    }
    if parts.len() < 2 {
        return Ok(Prepared::default());
    }

    // Times from the screen files as they are on disk.
    let mut lens = Vec::new();
    for p in &parts {
        let (file, _) = p.track("screen").ok_or_else(|| format!("part {} has no screen", p.dir))?;
        lens.push(video_len_us(ffprobe, &abs(root, p, file), p.fps())?);
    }
    let offsets: Vec<i64> = parts.iter().map(Part::screen_offset).collect();
    let durations: Vec<i64> = parts.iter().map(|p| p.duration_us).collect();
    let t = times(&offsets, &lens, &durations);

    let joined = root.join(JOINED_DIR);
    fs::create_dir_all(&joined).map_err(|e| format!("could not make {JOINED_DIR}: {e}"))?;
    let stamp = build_stamp(root, &parts, &t);
    let fresh = fs::read_to_string(joined.join(STAMP)).ok().and_then(|s| serde_json::from_str::<Value>(&s).ok()) == Some(stamp.clone());
    let tracks = joined_tracks(&doc, &parts);
    let all_there = ["screen", "mic", "system", "camera"]
        .iter()
        .filter_map(|k| tracks.get(*k)?.get("file")?.as_str())
        .all(|f| root.join(f).is_file());
    if !(fresh && all_there) {
        let _ = fs::remove_file(joined.join(STAMP));
        join_screen(root, ffmpeg, ffprobe, &parts)?;
        if tracks.get("camera").is_some() {
            join_camera(root, ffmpeg, ffprobe, &parts, &t, &tracks["camera"])?;
        }
        for (kind, layout) in [("mic", "mono"), ("system", "stereo")] {
            if tracks.get(kind).is_some() {
                join_audio(root, ffmpeg, &parts, &t, kind, layout)?;
            }
        }
        write_atomic(&joined, STAMP, &serde_json::to_string_pretty(&stamp).unwrap_or_default()).map_err(|e| e.to_string())?;
    }

    // project.json: parts, total length, joined tracks, the new parts' live zooms and presets.
    let entries: Vec<Value> = parts
        .iter()
        .zip(&t.start_us)
        .map(|(p, s)| {
            let mut o = serde_json::Map::new();
            o.insert("dir".into(), json!(p.dir));
            o.insert("startUs".into(), json!(s));
            o.insert("durationUs".into(), json!(p.duration_us));
            o.insert("source".into(), p.source.clone());
            o.insert("tracks".into(), p.tracks.clone());
            for (k, v) in &p.extra {
                o.insert(k.clone(), v.clone());
            }
            Value::Object(o)
        })
        .collect();
    let before = doc.clone();
    doc["parts"] = Value::Array(entries);
    doc["durationUs"] = json!(t.total_us);
    doc["tracks"] = tracks;
    for (i, take) in &adopted {
        merge_take(&mut doc, take, *i + 1, t.start_us[*i], t.total_us);
    }
    if doc != before {
        let text = serde_json::to_string_pretty(&doc).map_err(|e| e.to_string())? + "\n";
        write_atomic(root, "project.json", &text).map_err(|e| format!("could not save project.json: {e}"))?;
    }
    Ok(Prepared { new_part_us: adopted.first().map(|(i, _)| t.from_us[*i]), has_parts: true })
}

/// A new part's live zooms (shifted, ids `pN-`) and its presets that the project lacks.
fn merge_take(doc: &mut Value, take: &Value, n: usize, start_us: i64, total_us: i64) {
    let pre = format!("p{n}-");
    let shifted: Vec<Value> = take["edits"]["zooms"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|z| {
            let mut z = z.clone();
            let s = z.get("startUs")?.as_i64()? + start_us;
            let e = (z.get("endUs")?.as_i64()? + start_us).min(total_us);
            if e <= s {
                return None;
            }
            z["startUs"] = json!(s);
            z["endUs"] = json!(e);
            z["id"] = json!(format!("{pre}{}", z.get("id").and_then(Value::as_str).unwrap_or("z")));
            Some(z)
        })
        .collect();
    if !shifted.is_empty() {
        if !doc["edits"].is_object() {
            doc["edits"] = json!({});
        }
        let zooms = doc["edits"]["zooms"].as_array().cloned().unwrap_or_default();
        doc["edits"]["zooms"] = Value::Array(zooms.into_iter().chain(shifted).collect());
    }
    let have: Vec<String> = doc["zoomPresets"].as_array().into_iter().flatten().filter_map(|p| p.get("id")?.as_str().map(str::to_string)).collect();
    let extra: Vec<Value> = take["zoomPresets"].as_array().into_iter().flatten().filter(|p| p.get("id").and_then(Value::as_str).is_some_and(|id| !have.iter().any(|h| h == id))).cloned().collect();
    if !extra.is_empty() {
        let presets = doc["zoomPresets"].as_array().cloned().unwrap_or_default();
        doc["zoomPresets"] = Value::Array(presets.into_iter().chain(extra).collect());
    }
}

/// The top-level tracks with parts: the joined copies. The mic and computer sound keep the
/// project's volume and mute; the camera takes the first part camera's size.
fn joined_tracks(doc: &Value, parts: &[Part]) -> Value {
    let prev = &doc["tracks"];
    let mut t = json!({ "screen": { "file": format!("{JOINED_DIR}/screen.mp4"), "offsetUs": parts[0].screen_offset() } });
    for kind in ["mic", "system"] {
        if parts.iter().any(|p| p.track(kind).is_some()) {
            let from = if prev.get(kind).is_some() { &prev[kind] } else { parts.iter().find_map(|p| p.tracks.get(kind)).unwrap_or(&Value::Null) };
            let mut tr = from.clone();
            if !tr.is_object() {
                tr = json!({});
            }
            tr["file"] = json!(format!("{JOINED_DIR}/{kind}.wav"));
            tr["offsetUs"] = json!(0);
            if tr.get("volume").is_none() {
                tr["volume"] = json!(1);
            }
            if tr.get("muted").is_none() {
                tr["muted"] = json!(false);
            }
            t[kind] = tr;
        }
    }
    if let Some(cam) = parts.iter().find_map(|p| p.tracks.get("camera")) {
        let w = cam.get("width").and_then(Value::as_i64).unwrap_or(1280);
        let h = cam.get("height").and_then(Value::as_i64).unwrap_or(720);
        t["camera"] = json!({ "file": format!("{JOINED_DIR}/camera.mp4"), "offsetUs": 0, "width": w / 2 * 2, "height": h / 2 * 2, "fps": CAMERA_FPS });
    }
    t
}

fn build_stamp(root: &Path, parts: &[Part], t: &Times) -> Value {
    let files: Vec<Value> = parts
        .iter()
        .map(|p| {
            let mut o = serde_json::Map::new();
            o.insert("dir".into(), json!(p.dir));
            for kind in ["screen", "mic", "system", "camera"] {
                if let Some((file, off)) = p.track(kind) {
                    o.insert(kind.into(), json!([file, off, file_stamp(&abs(root, p, file))]));
                }
            }
            Value::Object(o)
        })
        .collect();
    json!({ "version": 1, "parts": files, "startUs": t.start_us, "totalUs": t.total_us })
}

fn run_ffmpeg(ffmpeg: &Path, args: &[String], what: &str) -> Result<(), String> {
    let out = crate::ffmpeg::command(ffmpeg)
        .args(["-hide_banner", "-loglevel", "error", "-nostdin", "-y"])
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .output()
        .map_err(|e| format!("could not run ffmpeg: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        let err = String::from_utf8_lossy(&out.stderr);
        Err(format!("joining the {what} failed: {}", err.lines().rev().take(3).collect::<Vec<_>>().join(" / ")))
    }
}

/// Codec setup of a video file: codec, size, frame rate, pixel format, profile and extradata hash.
fn video_setup(ffprobe: &Path, file: &Path) -> Option<String> {
    let out = crate::ffmpeg::command(ffprobe)
        .args(["-v", "error", "-select_streams", "v:0", "-show_entries", "stream=codec_name,profile,width,height,r_frame_rate,pix_fmt,extradata_hash", "-show_data_hash", "sha256", "-of", "csv=p=0"])
        .arg(file)
        .stdin(Stdio::null())
        .output()
        .ok()?;
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (out.status.success() && !s.is_empty()).then_some(s)
}

fn concat_list(dir: &Path, name: &str, files: &[PathBuf]) -> Result<PathBuf, String> {
    let text: String = files.iter().map(|f| format!("file '{}'\n", f.to_string_lossy().replace('\\', "/").replace('\'', "'\\''"))).collect();
    let path = dir.join(name);
    fs::write(&path, text).map_err(|e| e.to_string())?;
    Ok(path)
}

/// Copy `tmp` over `out` (rename).
fn put(tmp: &Path, out: &Path) -> Result<(), String> {
    fs::rename(tmp, out).map_err(|e| format!("could not move {} into place: {e}", out.display()))
}

fn s(us: i64) -> String {
    format!("{:.6}", us as f64 / 1e6)
}

/// The joined screen: a stream copy when every part has the same codec setup, else one re-encode.
fn join_screen(root: &Path, ffmpeg: &Path, ffprobe: &Path, parts: &[Part]) -> Result<(), String> {
    let joined = root.join(JOINED_DIR);
    let files: Vec<PathBuf> = parts.iter().map(|p| abs(root, p, p.track("screen").map_or("screen.mp4", |t| t.0))).collect();
    let setups: Vec<Option<String>> = files.iter().map(|f| video_setup(ffprobe, f)).collect();
    let same = setups.iter().all(|s| s.is_some() && *s == setups[0]);
    let list = concat_list(&joined, "screen.txt", &files)?;
    let tmp = joined.join("screen.tmp.mp4");
    let mut args: Vec<String> = ["-f", "concat", "-safe", "0", "-i"].iter().map(|s| s.to_string()).collect();
    args.push(list.to_string_lossy().into_owned());
    if same {
        args.extend(["-map", "0:v:0", "-c", "copy"].iter().map(|s| s.to_string()));
    } else {
        let fps = parts[0].fps();
        let w = parts[0].source.get("width").and_then(Value::as_i64).unwrap_or(1920) / 2 * 2;
        let h = parts[0].source.get("height").and_then(Value::as_i64).unwrap_or(1080) / 2 * 2;
        let vf = format!("scale={w}:{h}:force_original_aspect_ratio=decrease,pad={w}:{h}:(ow-iw)/2:(oh-ih)/2,setsar=1,fps={fps}");
        args.extend(["-map", "0:v:0", "-vf", &vf, "-c:v", "libx264", "-preset", "veryfast", "-crf", "18", "-bf", "0", "-pix_fmt", "yuv420p"].iter().map(|s| s.to_string()));
    }
    args.extend(["-f", "mp4"].iter().map(|s| s.to_string()));
    args.push(tmp.to_string_lossy().into_owned());
    let r = run_ffmpeg(ffmpeg, &args, "screen");
    let _ = fs::remove_file(&list);
    r?;
    put(&tmp, &joined.join("screen.mp4"))
}

/// The joined camera: one cached piece per part (30 fps, the camera size, black where a part has no
/// camera), each exactly as long as the part's stretch, then a stream copy of the pieces.
fn join_camera(root: &Path, ffmpeg: &Path, ffprobe: &Path, parts: &[Part], t: &Times, cam: &Value) -> Result<(), String> {
    let joined = root.join(JOINED_DIR);
    let w = cam["width"].as_i64().unwrap_or(1280);
    let h = cam["height"].as_i64().unwrap_or(720);
    let mut pieces = Vec::new();
    for (i, p) in parts.iter().enumerate() {
        let from = t.from_us[i];
        let to = t.from_us.get(i + 1).copied().unwrap_or(t.total_us);
        let frames = count_at(from, to, CAMERA_FPS);
        let local_from = from - t.start_us[i];
        let key = json!([w, h, frames, local_from, p.track("camera").map(|(f, o)| json!([f, o, file_stamp(&abs(root, p, f))]))]);
        let piece = joined.join(format!("camera.{}.mp4", i + 1));
        let piece_stamp = joined.join(format!("camera.{}.json", i + 1));
        if piece.is_file() && fs::read_to_string(&piece_stamp).ok().and_then(|s| serde_json::from_str::<Value>(&s).ok()) == Some(key.clone()) {
            pieces.push(piece);
            continue;
        }
        let _ = fs::remove_file(&piece_stamp);
        let mut args: Vec<String> = Vec::new();
        match p.track("camera") {
            Some((file, off)) => {
                // Camera frame at the part's time u is at file time u - off; the piece starts at local_from.
                args.extend(["-itsoffset".to_string(), s(off - local_from), "-i".into(), abs(root, p, file).to_string_lossy().into_owned()]);
            }
            None => args.extend(["-f".to_string(), "lavfi".into(), "-i".into(), format!("color=c=black:s={w}x{h}:r={CAMERA_FPS}")]),
        }
        let vf = format!("scale={w}:{h}:force_original_aspect_ratio=decrease,pad={w}:{h}:(ow-iw)/2:(oh-ih)/2,setsar=1,fps={CAMERA_FPS}:start_time=0,tpad=stop_mode=clone:stop_duration=36000");
        let tmp = joined.join(format!("camera.{}.tmp.mp4", i + 1));
        args.extend(
            ["-map", "0:v:0", "-vf", &vf, "-frames:v", &frames.max(1).to_string(), "-an", "-c:v", "libx264", "-preset", "veryfast", "-crf", "20", "-bf", "0", "-g", "60", "-pix_fmt", "yuv420p", "-f", "mp4"]
                .iter()
                .map(|s| s.to_string()),
        );
        args.push(tmp.to_string_lossy().into_owned());
        run_ffmpeg(ffmpeg, &args, "camera")?;
        put(&tmp, &piece)?;
        fs::write(&piece_stamp, key.to_string()).map_err(|e| e.to_string())?;
        pieces.push(piece);
    }
    let setups: Vec<Option<String>> = pieces.iter().map(|f| video_setup(ffprobe, f)).collect();
    let same = setups.iter().all(|s| s.is_some() && *s == setups[0]);
    let list = concat_list(&joined, "camera.txt", &pieces)?;
    let tmp = joined.join("camera.tmp.mp4");
    let mut args: Vec<String> = ["-f", "concat", "-safe", "0", "-i"].iter().map(|s| s.to_string()).collect();
    args.push(list.to_string_lossy().into_owned());
    let codec: &[&str] = if same { &["-c", "copy"] } else { &["-c:v", "libx264", "-preset", "veryfast", "-crf", "20", "-bf", "0", "-g", "60", "-pix_fmt", "yuv420p"] };
    args.extend(["-map", "0:v:0"].iter().chain(codec).chain(&["-f", "mp4"]).map(|s| s.to_string()));
    args.push(tmp.to_string_lossy().into_owned());
    let r = run_ffmpeg(ffmpeg, &args, "camera");
    let _ = fs::remove_file(&list);
    r?;
    put(&tmp, &joined.join("camera.mp4"))
}

/// The joined mic or computer sound: each part's stretch cut and padded to its exact length on the
/// project clock (silence where the part has none), 48 kHz 16-bit, then joined. Offset 0.
fn join_audio(root: &Path, ffmpeg: &Path, parts: &[Part], t: &Times, kind: &str, layout: &str) -> Result<(), String> {
    let joined = root.join(JOINED_DIR);
    let mut args: Vec<String> = Vec::new();
    let mut graph = String::new();
    let mut input = 0usize;
    for (i, p) in parts.iter().enumerate() {
        let from = t.from_us[i];
        let to = t.from_us.get(i + 1).copied().unwrap_or(t.total_us);
        let samples = count_at(from, to, RATE).max(1);
        let local_from = from - t.start_us[i];
        match p.track(kind) {
            Some((file, off)) if abs(root, p, file).is_file() => {
                args.extend(["-i".to_string(), abs(root, p, file).to_string_lossy().into_owned()]);
                // File time of the stretch start; before the file starts, silence is put in front.
                let skip = local_from - off;
                let head = if skip >= 0 {
                    format!("atrim=start_sample={},asetpts=PTS-STARTPTS,", count_at(0, skip, RATE))
                } else {
                    format!("adelay=delays={}S:all=1,", count_at(0, -skip, RATE))
                };
                graph.push_str(&format!(
                    "[{input}:a]aresample={RATE},aformat=sample_fmts=s16:sample_rates={RATE}:channel_layouts={layout},{head}apad=whole_len={samples},atrim=end_sample={samples}[a{i}];"
                ));
                input += 1;
            }
            _ => graph.push_str(&format!("anullsrc=r={RATE}:cl={layout},atrim=end_sample={samples},aformat=sample_fmts=s16[a{i}];")),
        }
    }
    for i in 0..parts.len() {
        graph.push_str(&format!("[a{i}]"));
    }
    graph.push_str(&format!("concat=n={}:v=0:a=1[out]", parts.len()));
    let tmp = joined.join(format!("{kind}.tmp.wav"));
    args.extend(["-filter_complex".to_string(), graph, "-map".into(), "[out]".into(), "-c:a".into(), "pcm_s16le".into(), "-ar".into(), RATE.to_string(), "-f".into(), "wav".into()]);
    args.push(tmp.to_string_lossy().into_owned());
    run_ffmpeg(ffmpeg, &args, if kind == "mic" { "mic" } else { "computer sound" })?;
    put(&tmp, &joined.join(format!("{kind}.wav")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parts_follow_each_other_frame_after_frame() {
        // Part 1: screen from 10 ms, 2 s of frames, 2.01 s long. Part 2: screen from 4 ms, 1 s.
        let t = times(&[10_000, 4_000], &[2_000_000, 1_000_000], &[2_010_000, 1_004_000]);
        assert_eq!(t.start_us, vec![0, 2_006_000]);
        assert_eq!(t.from_us, vec![0, 2_010_000]);
        assert_eq!(t.total_us, 3_010_000);
        // Three parts: the joined screen has no gap and no overlap.
        let t = times(&[0, 0, 0], &[1_000_000, 500_000, 250_000], &[1_000_000, 500_000, 250_000]);
        assert_eq!(t.start_us, vec![0, 1_000_000, 1_500_000]);
        assert_eq!(t.total_us, 1_750_000);
    }

    #[test]
    fn counts_never_drift() {
        let a = count_at(0, 1_016_666, 30) + count_at(1_016_666, 2_033_333, 30) + count_at(2_033_333, 3_000_000, 30);
        assert_eq!(a, 90);
        assert_eq!(count_at(0, 1_000_000, RATE), 48_000);
    }

    #[test]
    fn part_numbers_and_next() {
        let root = std::env::temp_dir().join(format!("marz-parts-n-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        assert_eq!(next_part_number(&root), 2);
        for d in ["parts/2.marz", "parts/10.marz", "parts/x.marz", "parts/1.marz", "parts/3"] {
            fs::create_dir_all(root.join(d)).unwrap();
        }
        assert_eq!(part_numbers(&root), vec![2, 10]);
        assert_eq!(next_part_number(&root), 11);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_new_part_brings_its_live_zooms_and_presets() {
        let mut doc = json!({ "zoomPresets": [{ "id": "p1", "name": "A" }], "edits": { "zooms": [{ "id": "z1", "startUs": 0, "endUs": 5 }] } });
        let take = json!({ "zoomPresets": [{ "id": "p1", "name": "B" }, { "id": "p2", "name": "C" }], "edits": { "zooms": [{ "id": "z1", "startUs": 10, "endUs": 90 }] } });
        merge_take(&mut doc, &take, 2, 1000, 1050);
        assert_eq!(doc["edits"]["zooms"][1], json!({ "id": "p2-z1", "startUs": 1010, "endUs": 1050 }));
        assert_eq!(doc["zoomPresets"].as_array().unwrap().iter().map(|p| p["name"].as_str().unwrap()).collect::<Vec<_>>(), ["A", "C"]);
    }

    /// Two tiny takes made with FFmpeg: the joined files are as long as the project, and a second
    /// prepare changes nothing. Skipped without FFmpeg.
    #[test]
    fn joins_two_takes_end_to_end() {
        let (Ok(ffmpeg), Ok(ffprobe)) = (crate::ffmpeg::find_ffmpeg(), crate::ffmpeg::find_ffprobe()) else {
            eprintln!("ffmpeg missing: skipped");
            return;
        };
        let root = std::env::temp_dir().join(format!("marz-parts-join-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let take = |dir: &Path, secs: f64, color: &str, camera: bool| {
            fs::create_dir_all(dir).unwrap();
            let run = |a: &[&str]| assert!(crate::ffmpeg::command(&ffmpeg).args(["-hide_banner", "-loglevel", "error", "-y"]).args(a).status().unwrap().success());
            let d = format!("{secs}");
            run(&["-f", "lavfi", "-i", &format!("color=c={color}:s=320x240:r=60"), "-t", &d, "-c:v", "libx264", "-bf", "0", "-pix_fmt", "yuv420p", "-movflags", "+frag_keyframe+empty_moov", dir.join("screen.mp4").to_str().unwrap()]);
            run(&["-f", "lavfi", "-i", "sine=f=440:r=48000", "-t", &d, "-ac", "1", "-c:a", "pcm_s16le", dir.join("mic.wav").to_str().unwrap()]);
            if camera {
                run(&["-f", "lavfi", "-i", "testsrc2=s=160x120:r=30", "-t", &d, "-c:v", "libx264", "-bf", "0", "-pix_fmt", "yuv420p", dir.join("camera.mp4").to_str().unwrap()]);
            }
            let us = (secs * 1e6) as i64;
            let mut tracks = json!({ "screen": { "file": "screen.mp4", "offsetUs": 0 }, "mic": { "file": "mic.wav", "offsetUs": 5000, "volume": 1, "muted": false } });
            if camera {
                tracks["camera"] = json!({ "file": "camera.mp4", "offsetUs": 20000, "width": 160, "height": 120, "fps": 30 });
            }
            let doc = json!({ "version": 1, "id": "x", "name": "t", "createdAt": "2026-11-30T00:00:00Z", "durationUs": us, "source": { "width": 320, "height": 240, "fps": 60 }, "tracks": tracks, "output": { "width": 1920, "height": 1080, "fps": 60 }, "zoomPresets": [], "edits": { "zooms": [{ "id": "z1", "startUs": 100000, "endUs": 200000 }], "cuts": [] } });
            fs::write(dir.join("project.json"), serde_json::to_string_pretty(&doc).unwrap()).unwrap();
        };
        take(&root, 1.0, "red", true);
        assert_eq!(prepare(&root, &ffmpeg, &ffprobe).unwrap(), Prepared::default());
        // A part killed before anything was written (only the crash marker) never blocks the project.
        fs::create_dir_all(root.join("parts/3.marz")).unwrap();
        fs::write(root.join("parts/3.marz").join(crate::project::CRASH_MARKER), "{}").unwrap();
        assert_eq!(prepare(&root, &ffmpeg, &ffprobe).unwrap(), Prepared::default());
        take(&root.join("parts/2.marz"), 0.5, "blue", false);
        let p = prepare(&root, &ffmpeg, &ffprobe).unwrap();
        assert_eq!(p, Prepared { new_part_us: Some(1_000_000), has_parts: true });
        let doc = read_json(&root.join("project.json")).unwrap();
        assert_eq!(doc["durationUs"], json!(1_500_000));
        assert_eq!(doc["parts"][1]["startUs"], json!(1_000_000));
        assert_eq!(doc["parts"][0]["tracks"]["screen"]["file"], json!("screen.mp4"));
        assert_eq!(doc["tracks"]["screen"]["file"], json!("cache/joined/screen.mp4"));
        assert_eq!(doc["edits"]["zooms"][1]["id"], json!("p2-z1"));
        let len = |f: &str| video_len_us(&ffprobe, &root.join(JOINED_DIR).join(f), if f.starts_with("camera") { 30 } else { 60 }).unwrap();
        assert_eq!(len("screen.mp4"), 1_500_000);
        assert_eq!(len("camera.mp4"), 1_500_000);
        let out = crate::ffmpeg::command(&ffprobe)
            .args(["-v", "error", "-show_entries", "stream=duration_ts,channels", "-of", "csv=p=0"])
            .arg(root.join(JOINED_DIR).join("mic.wav"))
            .output()
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "1,72000", "1.5 s of mono 48 kHz");
        // Nothing changed: nothing is made again.
        let before = fs::metadata(root.join(JOINED_DIR).join("screen.mp4")).unwrap().modified().unwrap();
        assert_eq!(prepare(&root, &ffmpeg, &ffprobe).unwrap(), Prepared { new_part_us: None, has_parts: true });
        assert_eq!(fs::metadata(root.join(JOINED_DIR).join("screen.mp4")).unwrap().modified().unwrap(), before);
        let _ = fs::remove_dir_all(&root);
    }
}
