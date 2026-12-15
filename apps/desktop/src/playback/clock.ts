import type { Project } from "@marz/format";
import type { Segment } from "@marz/timeline";

/** Where playback should be for source time `srcUs`: itself, the start of the next kept segment, or null at the end. */
export function nextPlaybackTime(segs: Segment[], srcUs: number): number | null {
  for (const s of segs) {
    if (srcUs < s.srcStartUs) return s.srcStartUs;
    if (srcUs < s.srcEndUs) return srcUs;
  }
  return null;
}

/** A video seek can land a little before the time asked for (the decoder reports the frame it shows).
 *  Inside this much before a kept part, playback goes on instead of seeking again. Without it the
 *  player kept seeking to the same cut end and stuck in a loop or shook at every cut. */
export const SEEK_SLACK_US = 60_000;

/** Like `nextPlaybackTime`, for the play loop: a time just before a kept part counts as in it. */
export function playbackTarget(segs: Segment[], srcUs: number): number | null {
  for (const s of segs) {
    if (srcUs < s.srcStartUs - SEEK_SLACK_US) return s.srcStartUs;
    if (srcUs < s.srcEndUs) return srcUs;
  }
  return null;
}

/** True when playback has nothing left to play: the clock ran out of kept time, or the video element itself ended. */
export function playbackEnded(segs: Segment[], srcUs: number, videoEnded: boolean): boolean {
  return videoEnded || nextPlaybackTime(segs, srcUs) === null;
}

/** Where Play should start: the playhead if there is more to play, otherwise the first kept time; null if nothing is kept. */
export function startTimeForPlay(segs: Segment[], playheadUs: number): number | null {
  return nextPlaybackTime(segs, playheadUs) ?? segs[0]?.srcStartUs ?? null;
}

/** Presentation time in screen.mp4 (us) for source time `srcUs`. Frame 0 of the screen track was captured at
 *  `offsetUs` on the source clock and is presented at `firstFrameUs` in the file (0 for recordings without
 *  B-frames; the reorder delay, e.g. 50,000, for older ones). Preview and export share it. */
export function mediaTimeUs(project: Project, srcUs: number, firstFrameUs: number): number {
  return srcUs - project.tracks.screen.offsetUs + firstFrameUs;
}

/** Source time (us) of presentation time `mediaUs` in screen.mp4: the inverse of `mediaTimeUs`. */
export function sourceTimeUs(project: Project, mediaUs: number, firstFrameUs: number): number {
  return mediaUs - firstFrameUs + project.tracks.screen.offsetUs;
}

/** Audio further than this from the video is put back with a seek. A seek stalls the element while it
 *  buffers, so a small threshold re-seeked every few frames and the sound repeated tiny pieces. */
export const AUDIO_SEEK_S = 0.2;
/** Within this the audio plays at normal speed; between it and AUDIO_SEEK_S its speed is nudged. */
export const AUDIO_LOCK_S = 0.015;
/** The nudged speeds: 3% faster or slower, not heard as a pitch change (the element keeps the pitch). */
export const AUDIO_NUDGE = 0.03;

/** What an audio element should do this frame while the video plays. `wantS` is where the track should
 *  be (negative: the track has not started yet, its offset is still ahead). Before its start the track
 *  waits at 0, so it never runs ahead and then jumps back (the first stretch heard twice). While a seek
 *  is under way it is left alone; a big gap seeks once, a small one is closed by a speed nudge. While the
 *  video waits for data (still loading, or seeking) the sound waits too: playing on made it run ahead and
 *  get pulled back again and again, the first moment heard in a loop. */
export function audioStep(a: { wantS: number; currentS: number; paused: boolean; ended: boolean; videoPaused: boolean; seeking?: boolean; videoWaiting?: boolean }): {
  play?: true;
  pause?: true;
  seekS?: number;
  rate?: number;
} {
  if (a.wantS < 0) return a.paused ? {} : { pause: true, seekS: 0 };
  if (a.ended) return {};
  if (a.videoWaiting) return a.paused ? {} : { pause: true };
  const out: { play?: true; seekS?: number; rate?: number } = {};
  if (a.paused && !a.videoPaused) out.play = true;
  if (a.seeking) return out;
  const gap = a.wantS - a.currentS;
  if (Math.abs(gap) > AUDIO_SEEK_S) out.seekS = a.wantS;
  else out.rate = Math.abs(gap) <= AUDIO_LOCK_S ? 1 : gap > 0 ? 1 + AUDIO_NUDGE : 1 - AUDIO_NUDGE;
  return out;
}

/** A gap between the playhead's clock and the video bigger than this is a jump (cut, seek, stall): taken at once. */
export const PLAYHEAD_SNAP_US = 80_000;
/** How much of the gap to the video the playhead closes each frame. */
const PLAYHEAD_PULL = 0.1;

/** The playhead time to show this frame. `prev` is last frame's shown time and its frame time `prev.t`
 *  (ms, the animation frame's timestamp); `videoUs` the time the video reports now. The playhead runs on
 *  the frame clock and closes a tenth of its gap to the video each frame, so the uneven moment the video
 *  time is read at does not make it step unevenly. Waiting (loading or seeking): the video time as is. */
export function smoothPlayhead(prev: { us: number; t: number } | null, videoUs: number, t: number, waiting: boolean): { us: number; t: number } {
  if (!prev || waiting) return { us: videoUs, t };
  const ahead = prev.us + (t - prev.t) * 1000;
  const gap = videoUs - ahead;
  if (Math.abs(gap) > PLAYHEAD_SNAP_US) return { us: videoUs, t };
  return { us: ahead + gap * PLAYHEAD_PULL, t };
}
