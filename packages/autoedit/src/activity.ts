import { type AiDepth, type ClickEvent, type CursorEvent, type MarzEvent, type Project, type Rect } from "@marz/format";
import { lockAspect, suggestZooms } from "@marz/timeline";
import { DEPTH_WIDTH } from "./direction";
import type { ZoomCandidate } from "./ai/types";
import { describeRect, EMPTY_DIGEST, type ScreenDigest } from "./screen";

/** The cursor rests within this share of the source width. */
const DWELL_RADIUS = 0.035;
/** A rest shorter than this is not "pointing at something". */
const DWELL_MIN_US = 1_500_000;
const CLICK_GAP_US = 2_000_000;

const k = (project: Project) => project.output.width / project.output.height;

/** A rect of the depth's width centred on a point, in the output's aspect, inside the screen. */
export function rectAround(cx: number, cy: number, depth: AiDepth, project: Project): Rect {
  const w = DEPTH_WIDTH[depth];
  const kk = project.source.width / (k(project) * project.source.height);
  return lockAspect({ x: cx - w / 2, y: cy - (w * kk) / 2, w, h: w * kk }, k(project), project.source);
}

/** A rect that covers `r` (a change on screen) and is at least the depth's width; null when `r` is
 * so large that zooming to it would only jolt the picture. */
function rectCovering(r: Rect, depth: AiDepth, project: Project): Rect | null {
  const kk = project.source.width / (k(project) * project.source.height);
  const w = Math.max(DEPTH_WIDTH[depth], r.w * 1.25, (r.h * 1.25) / kk);
  if (w > 0.8) return null;
  return lockAspect({ x: r.x + r.w / 2 - w / 2, y: r.y + r.h / 2 - (w * kk) / 2, w, h: w * kk }, k(project), project.source);
}

/** Cursor rests: the cursor stays in one place with no click for a while. Logged cursor events are
 * moves, so a rest is the time until the next move. */
function dwells(events: MarzEvent[], project: Project, depth: AiDepth, clicks: ClickEvent[]): ZoomCandidate[] {
  const pts = events.filter((e): e is CursorEvent => e.type === "cursor").sort((a, b) => a.tUs - b.tUs);
  const sw = project.source.width;
  const out: ZoomCandidate[] = [];
  for (let i = 0; i < pts.length; ) {
    let j = i;
    while (j + 1 < pts.length && Math.hypot(pts[j + 1]!.x - pts[i]!.x, pts[j + 1]!.y - pts[i]!.y) <= DWELL_RADIUS * sw) j++;
    const endUs = j + 1 < pts.length ? pts[j + 1]!.tUs : project.durationUs;
    const startUs = pts[i]!.tUs;
    if (endUs - startUs >= DWELL_MIN_US && !clicks.some((c) => c.tUs >= startUs - 300_000 && c.tUs <= endUs)) {
      const cx = pts[i]!.x / sw;
      const cy = pts[i]!.y / project.source.height;
      const rect = rectAround(cx, cy, depth, project);
      out.push({ id: `d${out.length + 1}`, startUs, endUs: Math.min(endUs, startUs + 6_000_000), rect, kind: "dwell", note: `cursor rests, ${describeRect({ x: cx - 0.02, y: cy - 0.02, w: 0.04, h: 0.04 })}` });
    }
    i = j + 1;
  }
  return out;
}

/** Every place the AI may zoom, with what happened there: click clusters and single clicks, cursor
 * rests, and changes on screen from the scan. Ids are stable for the same events and scan. */
export function focusCandidates(events: MarzEvent[], project: Project, depth: AiDepth = "medium", screen: ScreenDigest = EMPTY_DIGEST): ZoomCandidate[] {
  const aspect = k(project);
  const sw = project.source.width;
  const sh = project.source.height;
  const out: ZoomCandidate[] = [];

  // Clusters of two or more clicks (the M2 candidates, ids k1..kN).
  for (const [i, z] of suggestZooms(events, project.source, aspect, { zoomScale: DEPTH_WIDTH[depth] }).sort((a, b) => a.startUs - b.startUs).entries())
    out.push({ id: `k${i + 1}`, startUs: z.startUs, endUs: z.endUs, rect: z.rect, kind: "click", note: `${describeRect(z.rect)}, several clicks` });

  // Single clicks not inside a cluster.
  const downs = events.filter((e): e is ClickEvent => e.type === "click" && e.state === "down").sort((a, b) => a.tUs - b.tUs);
  let n = 0;
  for (const [i, c] of downs.entries()) {
    const near = (o?: ClickEvent) => !!o && Math.abs(o.tUs - c.tUs) <= CLICK_GAP_US;
    if (near(downs[i - 1]) || near(downs[i + 1])) continue;
    const rect = rectAround(c.x / sw, c.y / sh, depth, project);
    out.push({ id: `l${++n}`, startUs: Math.max(0, c.tUs - 600_000), endUs: Math.min(project.durationUs, c.tUs + 1_800_000), rect, kind: "click", note: `${describeRect({ x: c.x / sw - 0.02, y: c.y / sh - 0.02, w: 0.04, h: 0.04 })}, one click` });
  }

  out.push(...dwells(events, project, depth, downs));

  // Changes on screen that no click explains.
  let m = 0;
  for (const mo of screen.moments) {
    const rect = rectCovering(mo.rect, depth, project);
    if (!rect) continue;
    out.push({ id: `c${++m}`, startUs: Math.max(0, mo.startUs - 300_000), endUs: Math.min(project.durationUs, mo.endUs + 600_000), rect, kind: "change", note: `picture changes: ${mo.note}` });
  }
  return out.sort((a, b) => a.startUs - b.startUs);
}
