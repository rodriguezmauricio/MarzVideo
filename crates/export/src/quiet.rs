//! Quiet typing: turns the mic down between sentences, so keyboard clicks (and other sounds while he
//! is not talking) drop out of the cleaned copy. Speech ranges come from the transcript. The sound
//! while he talks is untouched, and nothing is cut, so the length and the sync stay the same.

use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;

/// Sound kept before a word starts and after it ends (Whisper times are a little tight).
pub const PAD_BEFORE_US: u64 = 250_000;
pub const PAD_AFTER_US: u64 = 400_000;
/// Gaps shorter than this between padded words stay as they are (breaths, short pauses).
pub const MIN_GAP_US: u64 = 500_000;
/// How far the gaps go down: -30 dB. Not full silence, so it never sounds like a hole.
pub const FLOOR: f32 = 0.0316;
/// Length of the fade into and out of a quiet gap.
pub const RAMP_US: u64 = 40_000;

/// The quiet gaps, microseconds, from speech ranges: everything outside padded speech, gaps under
/// `MIN_GAP_US` dropped. Speech need not be sorted.
pub fn quiet_gaps(speech: &[(u64, u64)], length_us: u64) -> Vec<(u64, u64)> {
    let mut padded: Vec<(u64, u64)> = speech
        .iter()
        .filter(|(a, b)| b > a)
        .map(|(a, b)| (a.saturating_sub(PAD_BEFORE_US), (b + PAD_AFTER_US).min(length_us)))
        .collect();
    padded.sort();
    let mut gaps = Vec::new();
    let mut at = 0u64;
    for (a, b) in padded {
        if a > at && a - at >= MIN_GAP_US {
            gaps.push((at, a));
        }
        at = at.max(b);
    }
    if length_us > at && length_us - at >= MIN_GAP_US {
        gaps.push((at, length_us));
    }
    gaps
}

/// Gain for interleaved frames `0..frames` at `rate`: 1 in speech, `FLOOR` inside gaps, with ramps
/// inside each gap's edges.
fn apply_gain(samples: &mut [i16], channels: usize, rate: u32, gaps: &[(u64, u64)]) {
    let frames = samples.len() / channels.max(1);
    let to_frame = |us: u64| ((us as u128 * rate as u128) / 1_000_000) as usize;
    let ramp = to_frame(RAMP_US).max(1);
    for &(a, b) in gaps {
        let (fa, fb) = (to_frame(a).min(frames), to_frame(b).min(frames));
        if fb <= fa {
            continue;
        }
        let r = ramp.min((fb - fa) / 2).max(1);
        for f in fa..fb {
            let edge = (f - fa).min(fb - 1 - f);
            let g = if edge >= r { FLOOR } else { 1.0 - (1.0 - FLOOR) * (edge as f32 / r as f32) };
            for c in 0..channels {
                let s = &mut samples[f * channels + c];
                *s = (*s as f32 * g).round() as i16;
            }
        }
    }
}

/// Apply the gate in place to a 16-bit PCM WAV written by FFmpeg.
pub fn quiet_wav_file(path: &Path, speech: &[(u64, u64)]) -> Result<(), String> {
    let mut f = std::fs::OpenOptions::new().read(true).write(true).open(path).map_err(|e| e.to_string())?;
    let mut head = [0u8; 12];
    f.read_exact(&mut head).map_err(|e| e.to_string())?;
    if &head[0..4] != b"RIFF" || &head[8..12] != b"WAVE" {
        return Err("not a WAV file".into());
    }
    let (mut channels, mut rate, mut bits) = (0usize, 0u32, 0u16);
    loop {
        let mut ch = [0u8; 8];
        f.read_exact(&mut ch).map_err(|_| "no audio data in the WAV".to_string())?;
        let size = u32::from_le_bytes([ch[4], ch[5], ch[6], ch[7]]) as u64;
        let start = f.stream_position().map_err(|e| e.to_string())?;
        match &ch[0..4] {
            b"fmt " => {
                let mut fmt = vec![0u8; size as usize];
                f.read_exact(&mut fmt).map_err(|e| e.to_string())?;
                channels = u16::from_le_bytes([fmt[2], fmt[3]]) as usize;
                rate = u32::from_le_bytes([fmt[4], fmt[5], fmt[6], fmt[7]]);
                bits = u16::from_le_bytes([fmt[14], fmt[15]]);
            }
            b"data" => {
                if bits != 16 || channels == 0 || rate == 0 {
                    return Err(format!("unexpected WAV format ({bits} bit, {channels} ch, {rate} Hz)"));
                }
                // FFmpeg may leave the size at 0 or too large when streaming: read to the end.
                let end = f.seek(SeekFrom::End(0)).map_err(|e| e.to_string())?;
                let len = if size == 0 || start + size > end { end - start } else { size };
                f.seek(SeekFrom::Start(start)).map_err(|e| e.to_string())?;
                let mut bytes = vec![0u8; len as usize];
                f.read_exact(&mut bytes).map_err(|e| e.to_string())?;
                let mut samples: Vec<i16> = bytes.chunks_exact(2).map(|p| i16::from_le_bytes([p[0], p[1]])).collect();
                let frames = samples.len() / channels;
                let length_us = frames as u64 * 1_000_000 / rate as u64;
                apply_gain(&mut samples, channels, rate, &quiet_gaps(speech, length_us));
                for (i, s) in samples.iter().enumerate() {
                    let b = s.to_le_bytes();
                    bytes[2 * i] = b[0];
                    bytes[2 * i + 1] = b[1];
                }
                f.seek(SeekFrom::Start(start)).map_err(|e| e.to_string())?;
                f.write_all(&bytes).map_err(|e| e.to_string())?;
                return Ok(());
            }
            _ => {}
        }
        f.seek(SeekFrom::Start(start + size + (size & 1))).map_err(|e| e.to_string())?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gaps_are_the_padded_silences_between_words() {
        let speech = [(1_000_000, 2_000_000), (5_000_000, 6_000_000)];
        let g = quiet_gaps(&speech, 10_000_000);
        assert_eq!(g, vec![(0, 750_000), (2_400_000, 4_750_000), (6_400_000, 10_000_000)]);
    }

    #[test]
    fn short_pauses_are_left_alone() {
        let speech = [(1_000_000, 2_000_000), (2_700_000, 3_000_000)];
        assert_eq!(quiet_gaps(&speech, 3_400_000), vec![(0, 750_000)]);
    }

    #[test]
    fn no_speech_turns_it_all_down() {
        assert_eq!(quiet_gaps(&[], 2_000_000), vec![(0, 2_000_000)]);
    }

    #[test]
    fn gain_is_full_in_speech_and_low_in_gaps() {
        let rate = 1000;
        let mut s = vec![10_000i16; 2 * 2000];
        apply_gain(&mut s, 2, rate, &[(1_000_000, 2_000_000)]);
        assert_eq!(s[2 * 500], 10_000, "speech untouched");
        assert_eq!(s[2 * 1500], (10_000.0 * FLOOR).round() as i16, "middle of the gap");
        assert_eq!(s[2 * 1500 + 1], s[2 * 1500], "both channels");
        assert!(s[2 * 1010] > s[2 * 1500] && s[2 * 1010] < 10_000, "fades in");
    }

    #[test]
    fn rewrites_a_wav_in_place_and_keeps_its_length() {
        let dir = std::env::temp_dir().join(format!("marz-quiet-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("t.wav");
        let rate = 8000u32;
        let n = rate as usize * 2; // 2 s mono
        let data: Vec<u8> = (0..n).flat_map(|_| 8000i16.to_le_bytes()).collect();
        let mut w = Vec::new();
        w.extend(b"RIFF");
        w.extend(((36 + data.len()) as u32).to_le_bytes());
        w.extend(b"WAVEfmt ");
        w.extend(16u32.to_le_bytes());
        w.extend(1u16.to_le_bytes());
        w.extend(1u16.to_le_bytes());
        w.extend(rate.to_le_bytes());
        w.extend((rate * 2).to_le_bytes());
        w.extend(2u16.to_le_bytes());
        w.extend(16u16.to_le_bytes());
        w.extend(b"LIST");
        w.extend(4u32.to_le_bytes());
        w.extend(b"INFO");
        w.extend(b"data");
        w.extend((data.len() as u32).to_le_bytes());
        w.extend(&data);
        std::fs::write(&p, &w).unwrap();
        quiet_wav_file(&p, &[(0, 600_000)]).unwrap();
        let out = std::fs::read(&p).unwrap();
        assert_eq!(out.len(), w.len());
        let at = |i: usize| i16::from_le_bytes([out[out.len() - data.len() + 2 * i], out[out.len() - data.len() + 2 * i + 1]]);
        assert_eq!(at(100), 8000, "speech kept");
        assert_eq!(at(rate as usize * 3 / 2), (8000.0 * FLOOR).round() as i16, "after speech turned down");
    }
}
