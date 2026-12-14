// "All day" recording: the size line the setup bar shows before Record, and the pause line the
// recording bar shows while a never-record window is in front. The engine side is
// crates/capture/src/win/all_day.rs; the numbers are the 29 Nov measurement on this laptop (10 min
// of normal desk work, H.264 NVENC quality 28 at 1280 x 720, 10 fps; his voice as Opus 48 kbps).

/** Screen video per hour at 1280 x 720 (measured: 75 MB on office work; busy video is more). */
export const SCREEN_MB_PER_HOUR = 75;
/** His voice per hour as Opus 48 kbps mono (measured: 21 MB while talking, 16 MB in a quiet room). */
export const VOICE_MB_PER_HOUR = 21;
/** Computer sound per hour as Opus 64 kbps stereo, the most it can take (sound playing all hour).
 *  Not measured: quiet stretches cost almost nothing (VBR), so a real day is usually less. */
export const SYSTEM_MB_PER_HOUR = 29;
/** The box every "All day" picture fits in (crates/capture/src/ffmpeg.rs `ALL_DAY_MAX`). */
export const ALL_DAY_MAX = { width: 1280, height: 720 };

/** The recorded picture size for a capture of `w` x `h` (mirrors `all_day_size` in ffmpeg.rs). */
export function allDaySize(w: number, h: number): { width: number; height: number } {
  const k = Math.min(ALL_DAY_MAX.width / Math.max(w, 1), ALL_DAY_MAX.height / Math.max(h, 1), 1);
  const even = (v: number) => Math.max(Math.floor(v / 2) * 2, 2);
  return { width: even(w * k), height: even(h * k) };
}

/** Megabytes per hour for a capture of `w` x `h`, with or without the mic and the computer sound.
 *  The screen part scales with the recorded pixels (a small region is cheaper), never under 10 MB. */
export function allDayMbPerHour(w: number, h: number, mic: boolean, system = false): number {
  const out = allDaySize(w, h);
  const screen = Math.max(10, (SCREEN_MB_PER_HOUR * out.width * out.height) / (ALL_DAY_MAX.width * ALL_DAY_MAX.height));
  return Math.round(screen + (mic ? VOICE_MB_PER_HOUR : 0) + (system ? SYSTEM_MB_PER_HOUR : 0));
}

/** "About 96 MB per hour, 0.8 GB per 8 hours". */
export function allDaySizeLine(w: number, h: number, mic: boolean, system = false): string {
  const mb = allDayMbPerHour(w, h, mic, system);
  const day = (mb * 8) / 1000;
  const dayText = day < 1 ? day.toFixed(1) : day.toFixed(1).replace(/\.0$/, "");
  return `About ${mb} MB per hour, ${dayText} GB per 8 hours`;
}

/** The recording bar's line while a never-record window keeps it paused. */
export function pausedForLine(rule: string): string {
  return `Paused: "${rule}" is in front. Recording resumes when it leaves.`;
}
