import { cameraScenes, checklistItems, cursorSections, drawingStrokes, keyItems, mergePartEvents, parseProject, projectParts, type MarzEvent, type Project } from "@marz/format";
import { describe, expect, test } from "vitest";
import { importPartsLive } from "./parts";
import { importLiveChecklist } from "./checklist";
import { importLiveLayouts } from "./scenes";

const S = 1_000_000;
const project = (edits: object = {}, part2: object = {}): Project =>
  parseProject({
    version: 1, id: "p", name: "n", createdAt: "2026-11-30T00:00:00Z", durationUs: 30 * S,
    source: { width: 1920, height: 1080, fps: 60 },
    tracks: { screen: { file: "cache/joined/screen.mp4", offsetUs: 0 }, camera: { file: "cache/joined/camera.mp4", offsetUs: 0, width: 1280, height: 720, fps: 30 } },
    output: { width: 1920, height: 1080, fps: 60 },
    edits: { zooms: [], cuts: [], ...edits },
    parts: [
      { dir: "", startUs: 0, durationUs: 20 * S, tracks: { screen: { file: "screen.mp4", offsetUs: 0 }, camera: { file: "camera.mp4", offsetUs: 0 } } },
      { dir: "parts/2.marz", startUs: 20 * S, durationUs: 10 * S, tracks: { screen: { file: "screen.mp4", offsetUs: 0 }, camera: { file: "camera.mp4", offsetUs: 0 } }, ...part2 },
    ],
  });

const part1: MarzEvent[] = [
  { tUs: 2 * S, type: "layout", layout: "side" },
  { tUs: 5 * S, type: "layout", layout: "pip" },
  { tUs: 0, type: "checklist", op: "list", items: [{ id: "c1", text: "Pricing" }, { id: "c2", text: "Demo" }] },
  { tUs: 3 * S, type: "checklist", op: "tick", id: "c1", atUs: 3 * S, by: "auto" },
];
const part2: MarzEvent[] = [
  { tUs: 1 * S, type: "layout", layout: "camera" },
  { tUs: 2 * S, type: "key", keys: ["Ctrl", "S"] },
  { tUs: 3 * S, type: "cursorHidden", hidden: true },
  { tUs: 4 * S, type: "draw", op: "add", id: "s1", startUs: 3 * S, stroke: { tool: "pen", color: "accent", width: 6, points: [[1, 1], [50, 50]] } },
  { tUs: 0, type: "checklist", op: "list", items: [{ id: "c1", text: "Pricing" }, { id: "c2", text: "Demo" }, { id: "c3", text: "Outro" }] },
  { tUs: 6 * S, type: "checklist", op: "tick", id: "c2", atUs: 6 * S, by: "hand" },
  { tUs: 7 * S, type: "checklist", op: "tick", id: "c3", atUs: 7 * S, by: "auto" },
];

const opened = (p: Project) => {
  const events = mergePartEvents(projectParts(p), [part1, part2]);
  return { events, p: importLiveChecklist(events.filter((e) => e.tUs < 20 * S))(importLiveLayouts(events.filter((e) => e.tUs < 20 * S))(p)) };
};

describe("importPartsLive", () => {
  test("part 2's live marks land in its stretch with pN- ids, part 1 untouched, then marked", () => {
    const { events, p } = opened(project());
    const out = importPartsLive(events)(p);
    expect(cameraScenes(out).map((s) => [s.id, s.startUs / S, s.endUs / S, s.layout])).toEqual([
      ["live-layout-1", 2, 5, "side"],
      ["p2-live-layout-1", 21, 30, "camera"],
    ]);
    expect(keyItems(out).map((k) => [k.id, k.startUs / S])).toEqual([["p2-key-1", 22]]);
    expect(cursorSections(out).map((c) => [c.id, c.startUs / S, c.endUs / S, c.hide])).toEqual([["p2-live-cursor-1", 23, 30, true]]);
    expect(drawingStrokes(out).map((s) => [s.id, s.startUs / S, s.endUs / S])).toEqual([["p2-live-stroke-1", 23, 30]]);
    // Same topics are the same topic: c2 ticked in part 2, the new one added.
    expect(checklistItems(out).map((i) => [i.id, i.text, i.atUs === null ? null : i.atUs / S])).toEqual([
      ["c1", "Pricing", 3],
      ["c2", "Demo", 26],
      ["p2-c3", "Outro", 27],
    ]);
    expect(projectParts(out)[1]!.liveImported).toBe(true);
    expect(importPartsLive(events)(out)).toBe(out);
  });

  test("a part without the camera shows the screen only", () => {
    const out = importPartsLive([])(project({}, { tracks: { screen: { file: "screen.mp4", offsetUs: 0 } } }));
    expect(cameraScenes(out).map((s) => [s.id, s.startUs / S, s.endUs / S, s.layout])).toEqual([["p2-nocam", 20, 30, "screen"]]);
  });

  test("a part already imported is left alone", () => {
    const { events, p } = opened(project({}, { liveImported: true }));
    expect(importPartsLive(events)(p)).toBe(p);
  });
});
