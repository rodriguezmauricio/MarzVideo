import type { Rect } from "@marz/format";

/** What the screen scan (Rust, FFmpeg) returns: the screen track cut into a grid of cells, and for
 * each sampled moment the cells whose picture changed since the sample before. Only numbers leave
 * the machine: no frame, no pixel, no text is ever read or sent. */
export type ScreenScan = {
  cols: number;
  rows: number;
  /** Time between samples. */
  stepUs: number;
  samples: ScreenSample[];
};
/** `active`: pairs [cell index (row * cols + col), mean change 0..255] for the cells that changed. */
export type ScreenSample = { tUs: number; active: Array<[number, number]> };

/** Something that visibly happened on the screen, in a rect (normalized 0..1 of the source). */
export type ScreenMoment = { startUs: number; endUs: number; rect: Rect; strength: number; note: string };
export type ScreenDigest = {
  moments: ScreenMoment[];
  /** Times of page or scene changes: most of the screen changed at once. A zoom never spans one. */
  scenes: number[];
};

export const EMPTY_DIGEST: ScreenDigest = { moments: [], scenes: [] };

/** A cell counts as changed from this mean difference (0..255). */
const ACTIVE_MIN = 5;
/** This share of the cells changed at once: a page or scene change. */
const SCENE_SHARE = 0.4;
/** A cluster smaller than this is the mouse cursor or noise. */
const MIN_CELLS = 3;
/** Clusters of this area (cells) or less still count only when they last. */
const SUSTAIN_US = 500_000;
const MERGE_GAP_US = 1_000_000;
/** Keep the strongest moments only: the prompt stays small. */
const MAX_MOMENTS = 36;

type Box = { c0: number; r0: number; c1: number; r1: number; cells: number; mass: number };

/** Connected groups (8 neighbours) of changed cells in one sample. */
function clusters(active: Array<[number, number]>, cols: number): Box[] {
  const on = new Map<number, number>();
  for (const [i, v] of active) if (v >= ACTIVE_MIN) on.set(i, v);
  const seen = new Set<number>();
  const out: Box[] = [];
  for (const start of on.keys()) {
    if (seen.has(start)) continue;
    const stack = [start];
    seen.add(start);
    const box: Box = { c0: start % cols, r0: Math.floor(start / cols), c1: start % cols, r1: Math.floor(start / cols), cells: 0, mass: 0 };
    while (stack.length) {
      const i = stack.pop()!;
      const c = i % cols;
      const r = Math.floor(i / cols);
      box.cells++;
      box.mass += on.get(i)!;
      box.c0 = Math.min(box.c0, c);
      box.c1 = Math.max(box.c1, c);
      box.r0 = Math.min(box.r0, r);
      box.r1 = Math.max(box.r1, r);
      for (let dr = -1; dr <= 1; dr++)
        for (let dc = -1; dc <= 1; dc++) {
          if (!dr && !dc) continue;
          const cc = c + dc;
          const rr = r + dr;
          if (cc < 0 || cc >= cols) continue;
          const j = rr * cols + cc;
          if (on.has(j) && !seen.has(j)) {
            seen.add(j);
            stack.push(j);
          }
        }
    }
    out.push(box);
  }
  return out;
}

const overlapShare = (a: Box, b: Box) => {
  const w = Math.min(a.c1, b.c1) - Math.max(a.c0, b.c0) + 1;
  const h = Math.min(a.r1, b.r1) - Math.max(a.r0, b.r0) + 1;
  if (w <= 0 || h <= 0) return 0;
  const small = Math.min((a.c1 - a.c0 + 1) * (a.r1 - a.r0 + 1), (b.c1 - b.c0 + 1) * (b.r1 - b.r0 + 1));
  return (w * h) / small;
};

type Run = { startUs: number; endUs: number; box: Box; mass: number };

/** Plain words for where a rect sits and how big it is, for the AI prompt and the decisions list. */
export function describeRect(r: Rect): string {
  const cx = r.x + r.w / 2;
  const cy = r.y + r.h / 2;
  const col = cx < 1 / 3 ? "left" : cx > 2 / 3 ? "right" : "centre";
  const row = cy < 1 / 3 ? "top" : cy > 2 / 3 ? "bottom" : "middle";
  const where = col === "centre" && row === "middle" ? "centre" : col === "centre" ? row : row === "middle" ? col : `${row}-${col}`;
  const area = r.w * r.h;
  const size = area < 0.04 ? "small" : area < 0.15 ? "medium" : "large";
  const shape = r.w / r.h > 4 ? "wide strip" : r.h / r.w > 2.2 ? "tall strip" : "area";
  return `${size} ${shape} at ${where}`;
}

/** Turns a screen scan into the moments an editor would notice: a dialog or panel appearing, text
 * filling a field, content changing in one place; and the page changes that end a scene. Mouse
 * cursor movement alone is ignored (it never fills three cells). */
export function digestScreen(scan: ScreenScan): ScreenDigest {
  const { cols, rows, stepUs } = scan;
  const total = cols * rows;
  const scenes: number[] = [];
  const runs: Run[] = [];
  let lastScene = -Infinity;

  for (const s of scan.samples) {
    const changed = s.active.filter(([, v]) => v >= ACTIVE_MIN).length;
    if (changed >= total * SCENE_SHARE) {
      // One scene change spreads over a few samples (fades): keep the first.
      if (s.tUs - lastScene > 1_500_000) scenes.push(s.tUs);
      lastScene = s.tUs;
      continue;
    }
    for (const box of clusters(s.active, cols)) {
      if (box.cells < MIN_CELLS) continue;
      const run = runs.find((r) => s.tUs - r.endUs <= MERGE_GAP_US && overlapShare(r.box, box) >= 0.3);
      if (run) {
        run.endUs = s.tUs + stepUs;
        run.mass += box.mass / 255;
        run.box = { c0: Math.min(run.box.c0, box.c0), r0: Math.min(run.box.r0, box.r0), c1: Math.max(run.box.c1, box.c1), r1: Math.max(run.box.r1, box.r1), cells: Math.max(run.box.cells, box.cells), mass: 0 };
      } else runs.push({ startUs: s.tUs, endUs: s.tUs + stepUs, box, mass: box.mass / 255 });
    }
  }

  const moments: ScreenMoment[] = runs
    .filter((r) => r.endUs - r.startUs >= SUSTAIN_US || r.box.cells >= 8)
    .map((r) => {
      const rect: Rect = { x: r.box.c0 / cols, y: r.box.r0 / rows, w: (r.box.c1 - r.box.c0 + 1) / cols, h: (r.box.r1 - r.box.r0 + 1) / rows };
      return { startUs: r.startUs, endUs: r.endUs, rect, strength: Math.round(r.mass * 10) / 10, note: describeRect(rect) };
    })
    .sort((a, b) => b.strength - a.strength)
    .slice(0, MAX_MOMENTS)
    .sort((a, b) => a.startUs - b.startUs);
  return { moments, scenes };
}
