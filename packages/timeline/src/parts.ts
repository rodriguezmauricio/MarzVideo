// Record more (docs/superpowers/specs/2026-11-30-record-more-design.md): the live marks of a part
// recorded after the first become blocks once, in that part's stretch, with ids `pN-...`.
import { cameraEdits, cameraScenes, checklistEdits, drawingEdits, partWordPrefix, projectParts, rawCursorSections, rawKeys, rawKeyItems, readChecklistItem, type MarzEvent, type Project } from "@marz/format";
import type { Command } from "./commands";
import { importLiveChecklist } from "./checklist";
import { importLiveCursor } from "./cursor";
import { importLiveDrawings } from "./drawings";
import { importLiveKeys } from "./keys";
import { addScene, importLiveLayouts } from "./scenes";

type Raw = Record<string, unknown>;
const list = (v: unknown): unknown[] => (Array.isArray(v) ? v : []);
const reId = (items: unknown[], pre: string): unknown[] =>
  items.map((x) => (x && typeof x === "object" && typeof (x as Raw).id === "string" ? { ...(x as Raw), id: pre + (x as Raw).id } : x));

/** The project with every live list empty and every live flag cleared: the imports then see a fresh take. */
function fresh(p: Project, durationUs: number): Project {
  return {
    ...p,
    durationUs,
    edits: {
      ...p.edits,
      camera: { ...cameraEdits(p), scenes: [], liveImported: false },
      drawings: { ...drawingEdits(p), strokes: [], liveImported: false },
      cursor: { ...p.edits.cursor, sections: [], liveImported: false },
      keys: { ...rawKeys(p), items: [], liveImported: false },
      checklist: { ...checklistEdits(p), items: [], liveImported: false },
    } as Project["edits"],
  };
}

/** Import part `index`'s live marks (`events` already on the project's time) into `p`. */
function importOne(p: Project, index: number, events: MarzEvent[]): Project {
  const parts = projectParts(p);
  const part = parts[index];
  if (!part) return p;
  const start = Math.max(0, part.startUs);
  const end = Math.min(p.durationUs, part.startUs + part.durationUs);
  const mine = events.filter((e) => e.tUs >= start && e.tUs < end);
  const pre = partWordPrefix(index + 1);
  const done = [importLiveLayouts, importLiveDrawings, importLiveCursor, importLiveKeys, importLiveChecklist].reduce(
    (q, imp) => imp(mine)(q),
    fresh(p, end),
  );
  const d = done.edits as Raw;
  const e = p.edits as Raw;
  const edits: Raw = { ...e };
  const scenes = list((d.camera as Raw | undefined)?.scenes);
  if (scenes.length && p.tracks.camera) edits.camera = { ...cameraEdits(p), scenes: [...list(cameraEdits(p).scenes), ...reId(scenes, pre)] };
  const strokes = list((d.drawings as Raw | undefined)?.strokes);
  if (strokes.length) edits.drawings = { ...drawingEdits(p), strokes: [...list(drawingEdits(p).strokes), ...reId(strokes, pre)] };
  const sections = list((d.cursor as Raw | undefined)?.sections);
  if (sections.length) edits.cursor = { ...p.edits.cursor, sections: [...rawCursorSections(p), ...reId(sections, pre)] };
  const keys = list((d.keys as Raw | undefined)?.items);
  if (keys.length) edits.keys = { ...rawKeys(p), items: [...rawKeyItems(p), ...reId(keys, pre)] };
  // Checklist: a topic with the same text as one already there is the same topic (ticked if still open).
  const ticks = list((d.checklist as Raw | undefined)?.items);
  if (ticks.length) {
    const items = [...list(checklistEdits(p).items)];
    let added = false;
    for (const raw of ticks) {
      const t = readChecklistItem(raw);
      if (!t) continue;
      const key = t.text.trim().toLowerCase();
      const at = items.findIndex((r) => readChecklistItem(r)?.text.trim().toLowerCase() === key);
      if (at < 0) {
        items.push({ ...(raw as Raw), id: pre + t.id });
        added = true;
      } else if (readChecklistItem(items[at])?.atUs === null && t.atUs !== null) {
        items[at] = { ...(items[at] as Raw), atUs: t.atUs, ...(t.by ? { by: t.by } : {}) };
        added = true;
      }
    }
    if (added) edits.checklist = { ...checklistEdits(p), items };
  }
  return { ...p, edits: edits as Project["edits"] };
}

/** Turn the live marks of every part after the first that is not imported yet into blocks, then mark it.
 *  Returns `p` when there is nothing to do. Not an undo step (like the first-open imports). */
export const importPartsLive =
  (events: MarzEvent[]): Command =>
  (p) => {
    const parts = projectParts(p);
    const todo = parts.map((x, i) => (i > 0 && !x.liveImported ? i : -1)).filter((i) => i > 0);
    if (todo.length === 0) return p;
    let out = p;
    for (const i of todo) out = importOne(out, i, events);
    // A part recorded without the camera shows the screen only there (no black camera box).
    if (p.tracks.camera)
      parts.forEach((part, i) => {
        if (part.tracks.camera) return;
        const id = `${partWordPrefix(i + 1) || "p1-"}nocam`;
        if (cameraScenes(out).some((s) => s.id === id)) return;
        const startUs = i === 0 ? 0 : Math.max(0, part.startUs);
        const endUs = parts[i + 1]?.startUs ?? out.durationUs;
        out = addScene({ id, startUs, endUs, layout: "screen", origin: "manual" })(out);
      });
    // Mark them in the raw list (unknown fields and unreadable entries kept).
    const marked = new Set(todo.map((i) => parts[i]!.dir));
    const raw = list((out as { parts?: unknown }).parts).map((x) =>
      x && typeof x === "object" && marked.has((x as Raw).dir as string) ? { ...(x as Raw), liveImported: true } : x,
    );
    return { ...out, parts: raw } as Project;
  };
