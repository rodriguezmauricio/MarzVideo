import { describe, expect, test } from "vitest";
import { keptSegments } from "@marz/timeline";
import type { Project } from "@marz/format";
import { audioStep, mediaTimeUs, nextPlaybackTime, playbackTarget, SEEK_SLACK_US, smoothPlayhead, sourceTimeUs } from "./clock";

const D = 10_000_000;
const cut = (id: string, startUs: number, endUs: number) => ({ id, startUs, endUs });

describe("nextPlaybackTime", () => {
  const segs = keptSegments(D, [cut("a", 2_000_000, 5_000_000)]);

  test("outside cuts returns the same time", () => {
    expect(nextPlaybackTime(segs, 1_000_000)).toBe(1_000_000);
    expect(nextPlaybackTime(segs, 5_000_000)).toBe(5_000_000);
  });

  test("inside a cut jumps to the end of the cut", () => {
    expect(nextPlaybackTime(segs, 2_000_000)).toBe(5_000_000);
    expect(nextPlaybackTime(segs, 3_500_000)).toBe(5_000_000);
  });

  test("at or after the end returns null", () => {
    expect(nextPlaybackTime(segs, D)).toBeNull();
    expect(nextPlaybackTime(segs, D + 1)).toBeNull();
  });

  test("a cut at the very start jumps to the first kept time", () => {
    const s = keptSegments(D, [cut("a", 0, 1_000_000)]);
    expect(nextPlaybackTime(s, 0)).toBe(1_000_000);
  });

  test("nothing kept returns null", () => {
    expect(nextPlaybackTime([], 0)).toBeNull();
  });

  test("a tail cut returns null once playback reaches it", () => {
    const s = keptSegments(D, [cut("a", 8_000_000, D)]);
    expect(nextPlaybackTime(s, 8_500_000)).toBeNull();
  });
});

import { playbackEnded, startTimeForPlay } from "./clock";

describe("playbackEnded", () => {
  const segs = keptSegments(D, [cut("a", 2_000_000, 5_000_000)]);
  test("ended when the clock is past the last segment", () => {
    expect(playbackEnded(segs, D, false)).toBe(true);
  });
  test("ended when the video element ended even if the clock is short of the duration", () => {
    expect(playbackEnded(segs, D - 50_000, true)).toBe(true);
  });
  test("not ended mid-video", () => {
    expect(playbackEnded(segs, 1_000_000, false)).toBe(false);
  });
});

describe("startTimeForPlay", () => {
  const segs = keptSegments(D, [cut("a", 0, 1_000_000)]);
  test("resumes from the playhead when there is more to play", () => {
    expect(startTimeForPlay(segs, 4_000_000)).toBe(4_000_000);
  });
  test("restarts from the first kept time when the playhead is at the end", () => {
    expect(startTimeForPlay(segs, D)).toBe(1_000_000);
  });
  test("returns null when nothing is kept", () => {
    expect(startTimeForPlay([], 0)).toBeNull();
  });
});

describe("mediaTimeUs", () => {
  const project = { tracks: { screen: { file: "screen.mp4", offsetUs: 250_000 } } } as unknown as Project;

  test("subtracts the screen track offset", () => {
    expect(mediaTimeUs(project, 1_000_000, 0)).toBe(750_000);
    expect(mediaTimeUs(project, 0, 0)).toBe(-250_000);
  });

  test("frame 0 sits at the file's first presentation time", () => {
    // B-frame file: frame 0 is presented at 50 ms but was captured at offsetUs.
    expect(mediaTimeUs(project, 250_000, 50_000)).toBe(50_000);
    expect(mediaTimeUs(project, 1_000_000, 50_000)).toBe(800_000);
  });

  test("sourceTimeUs is the inverse", () => {
    for (const first of [0, 50_000, 66_667]) {
      for (const src of [0, 250_000, 1_234_567]) expect(sourceTimeUs(project, mediaTimeUs(project, src, first), first)).toBe(src);
    }
    expect(sourceTimeUs(project, 50_000, 50_000)).toBe(250_000);
  });
});

describe("audioStep", () => {
  const base = { currentS: 0, paused: true, ended: false, videoPaused: false };

  test("before the track starts, a playing track pauses at its start instead of running ahead", () => {
    expect(audioStep({ ...base, wantS: -0.3, currentS: 0.2, paused: false })).toEqual({ pause: true, seekS: 0 });
  });

  test("before the track starts, a paused track waits", () => {
    expect(audioStep({ ...base, wantS: -0.3 })).toEqual({});
  });

  test("once the track starts it plays", () => {
    expect(audioStep({ ...base, wantS: 0.01, currentS: 0 })).toEqual({ play: true, rate: 1 });
  });

  test("a big gap seeks once; while that seek runs nothing else happens", () => {
    expect(audioStep({ ...base, wantS: 2, currentS: 2.3, paused: false })).toEqual({ seekS: 2 });
    expect(audioStep({ ...base, wantS: 2.05, currentS: 2, paused: false, seeking: true })).toEqual({});
  });

  test("a small gap is closed with a speed nudge, not a seek", () => {
    expect(audioStep({ ...base, wantS: 2, currentS: 2.1, paused: false })).toEqual({ rate: 0.97 });
    expect(audioStep({ ...base, wantS: 2.1, currentS: 2, paused: false })).toEqual({ rate: 1.03 });
    expect(audioStep({ ...base, wantS: 2, currentS: 2.01, paused: false })).toEqual({ rate: 1 });
  });

  test("while the video waits for data the sound waits too, so it never runs ahead and loops", () => {
    expect(audioStep({ ...base, wantS: 0.03, currentS: 0.25, paused: false, videoWaiting: true })).toEqual({ pause: true });
    expect(audioStep({ ...base, wantS: 0.03, currentS: 0.03, videoWaiting: true })).toEqual({});
  });

  test("an ended track is left alone", () => {
    expect(audioStep({ ...base, wantS: 5, currentS: 3, ended: true })).toEqual({});
  });
});


describe("playbackTarget", () => {
  const segs = [{ srcStartUs: 2_000_000, srcEndUs: 5_000_000, outStartUs: 0 }];
  test("jumps over a cut", () => {
    expect(playbackTarget(segs, 0)).toBe(2_000_000);
  });
  test("plays on when a seek landed just before the kept part", () => {
    expect(playbackTarget(segs, 2_000_000 - SEEK_SLACK_US + 1)).toBe(2_000_000 - SEEK_SLACK_US + 1);
  });
  test("ends after the last kept part", () => {
    expect(playbackTarget(segs, 5_000_000)).toBeNull();
  });
});

describe("smoothPlayhead", () => {
  test("moves evenly when the video time is read unevenly", () => {
    // Real time 16.667 ms per frame; the video time read 4 ms early or late in turn.
    let p = smoothPlayhead(null, 1_000_000, 0, false);
    const steps: number[] = [];
    for (let i = 1; i <= 120; i++) {
      const t = i * 16.667;
      const next = smoothPlayhead(p, 1_000_000 + t * 1000 + (i % 2 ? 4000 : -4000), t, false);
      steps.push(next.us - p.us);
      p = next;
    }
    const late = steps.slice(60);
    expect(Math.max(...late) - Math.min(...late)).toBeLessThan(2000);
  });
  test("takes a jump at once", () => {
    const p = smoothPlayhead({ us: 1_000_000, t: 0 }, 5_000_000, 16, false);
    expect(p.us).toBe(5_000_000);
  });
  test("follows the video as is while it waits", () => {
    expect(smoothPlayhead({ us: 1_000_000, t: 0 }, 1_000_000, 16, true).us).toBe(1_000_000);
  });
});
