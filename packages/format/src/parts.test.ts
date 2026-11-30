import { describe, expect, test } from "vitest";
import { parseProject, serializeProject } from "./project";
import { mergePartEvents, mergePartTranscripts, partPath, partStarts, projectParts, shiftEvents, type Part } from "./parts";
import type { MarzEvent } from "./events";
import type { Transcript } from "./transcript";

const base = (extra: object = {}) =>
  parseProject({
    version: 1,
    id: "x",
    name: "Two parts",
    createdAt: "2026-11-30T10:00:00Z",
    durationUs: 15_000_000,
    source: { width: 1920, height: 1080, fps: 60 },
    tracks: { screen: { file: "cache/joined/screen.mp4", offsetUs: 0 } },
    output: { width: 1920, height: 1080, fps: 60 },
    ...extra,
  });

const parts = [
  { dir: "", startUs: 0, durationUs: 10_000_000, tracks: { screen: { file: "screen.mp4", offsetUs: 0 }, mic: { file: "mic.wav", offsetUs: 12_000 } } },
  { dir: "parts/2.marz", startUs: 9_990_000, durationUs: 5_010_000, tracks: { screen: { file: "screen.mp4", offsetUs: 10_000 } }, liveImported: true, future: 1 },
];

describe("parts", () => {
  test("an old project has no parts", () => {
    expect(projectParts(base())).toEqual([]);
    expect(partStarts(base())).toEqual([]);
  });

  test("reads the parts in time order and keeps unknown fields on save", () => {
    const p = base({ parts: [parts[1], parts[0]] });
    const list = projectParts(p);
    expect(list.map((x) => x.dir)).toEqual(["", "parts/2.marz"]);
    expect(list[0]!.liveImported).toBe(false);
    expect(list[1]!.liveImported).toBe(true);
    expect(list[0]!.tracks.mic).toEqual({ file: "mic.wav", offsetUs: 12_000 });
    expect(partStarts(p)).toEqual([{ n: 2, startUs: 9_990_000 }]);
    expect(JSON.parse(serializeProject(p)).parts[0].future).toBe(1);
  });

  test("never reads a folder outside parts/", () => {
    for (const dir of ["../x", "parts/../../x", "C:/x", "parts/2", "parts/0.marz", "sub/2.marz"]) {
      const p = base({ parts: [parts[0], { ...parts[1], dir }] });
      expect(projectParts(p)).toEqual([]); // one readable part is not a parts project
    }
  });

  test("paths", () => {
    expect(partPath({ dir: "" }, "events.jsonl")).toBe("events.jsonl");
    expect(partPath({ dir: "parts/2.marz" }, "events.jsonl")).toBe("parts/2.marz/events.jsonl");
  });

  test("events move onto the project's time, inner times too", () => {
    const ev: MarzEvent[] = [
      { tUs: 100, type: "cursor", x: 1, y: 2 },
      { tUs: 500, type: "draw", op: "add", id: "s1", startUs: 300, stroke: { tool: "pen", color: "accent", width: 4, points: [[0, 0]] } },
      { tUs: 900, type: "checklist", op: "tick", id: "c1", atUs: 700, by: "auto" },
    ];
    const s = shiftEvents(ev, 1000);
    expect(s.map((e) => e.tUs)).toEqual([1100, 1500, 1900]);
    expect((s[1] as { startUs: number }).startUs).toBe(1300);
    expect((s[2] as { atUs: number }).atUs).toBe(1700);
    const list = projectParts(base({ parts }));
    const merged = mergePartEvents(list, [[{ tUs: 9_995_000, type: "cursor", x: 0, y: 0 }], [{ tUs: 0, type: "cursor", x: 5, y: 5 }]]);
    expect(merged.map((e) => e.tUs)).toEqual([9_990_000, 9_995_000]);
  });

  test("transcripts merge with part 1's ids kept and later ids prefixed", () => {
    const t = (id: string, s: number): Transcript => ({
      version: 1,
      engine: "w",
      mic: { bytes: 1, modifiedAt: "x" },
      sections: [{ startUs: s, endUs: s + 1000, language: "en" }],
      words: [{ id, text: id, startUs: s, endUs: s + 500, p: 1 }],
    });
    const list = projectParts(base({ parts })) as Part[];
    const m = mergePartTranscripts(list, [t("w1", 100), t("w1", 200)])!;
    expect(m.words.map((w) => [w.id, w.startUs])).toEqual([["w1", 100], ["p2-w1", 9_990_200]]);
    expect(m.sections.map((s) => s.startUs)).toEqual([100, 9_990_200]);
    expect(mergePartTranscripts(list, [null, t("w1", 0)])!.words[0]!.id).toBe("p2-w1");
    expect(mergePartTranscripts(list, [null, null])).toBeNull();
  });
});
