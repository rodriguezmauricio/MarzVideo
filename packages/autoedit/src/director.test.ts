import { DEFAULT_AI_EDITS, aiDirection, parseProject, type MarzEvent, type Project, type Word } from "@marz/format";
import { describe, expect, test } from "vitest";
import { focusCandidates } from "./activity";
import { buildPrompt } from "./ai/prompt";
import { FakeProvider } from "./ai/fake";
import type { AiResult, EditPassInput } from "./ai/types";
import { validateResult } from "./ai/validate";
import { buildAiEdits } from "./build";
import { EDIT_STYLES, GAP_US, MOTION_EASE, cleanDirection, directionForStyle, styleById, styleOf, zoomBudget } from "./direction";
import { digestScreen, type ScreenScan } from "./screen";

const ms = (n: number) => n * 1000;
const W = (id: string, text: string, a: number, b: number): Word => ({ id, text, startUs: ms(a), endUs: ms(b), p: 0.9 });

function project(durationMs: number, ai: Record<string, unknown> = {}): Project {
  return parseProject({
    version: 1,
    id: "p",
    name: "t",
    createdAt: "2026-12-01T00:00:00Z",
    durationUs: ms(durationMs),
    source: { width: 1920, height: 1080, fps: 30 },
    tracks: { screen: { file: "screen.mp4", offsetUs: 0 } },
    output: { width: 1920, height: 1080, fps: 30 },
    edits: { ai: { ...DEFAULT_AI_EDITS, ...ai } },
  });
}

describe("edit styles", () => {
  test("ids are unique and every dial is allowed", () => {
    expect(new Set(EDIT_STYLES.map((s) => s.id)).size).toBe(EDIT_STYLES.length);
    for (const s of EDIT_STYLES) expect(cleanDirection(directionForStyle(s))).toEqual(directionForStyle(s));
  });

  test("the five styles differ in what the owner asked for: dynamic vs calm, funny vs serious", () => {
    const by = (id: string) => styleById(id)!;
    expect(by("punchy").energy).toBeGreaterThan(by("calm").energy);
    expect(by("punchy").paceUs).toBeLessThan(by("calm").paceUs);
    expect(GAP_US[by("punchy").gap]).toBeLessThan(GAP_US[by("calm").gap]);
    expect(by("funny").tone).toMatch(/punchline/i);
    expect(by("clean").tone).toMatch(/no decorative/i);
  });

  test("moving a dial away from a style reads as custom", () => {
    const s = styleById("punchy")!;
    const d = directionForStyle(s);
    expect(styleOf(d, s.paceUs)).toBe("punchy");
    expect(styleOf({ ...d, energy: 2 }, s.paceUs)).toBe("custom");
    expect(styleOf(d, s.paceUs + 10_000)).toBe("custom");
  });

  test("bad values on disk fall back to the defaults", () => {
    const d = aiDirection(project(20_000, { direction: { energy: 99, depth: "huge", motion: 4, gap: null, brief: 7 } }));
    expect(d).toMatchObject({ style: "clean", energy: 3, depth: "medium", motion: "smooth", gap: "normal", brief: "" });
  });

  test("zoom budget grows with energy and length, and a clip of 5 s or more is never left flat", () => {
    expect(zoomBudget(1, ms(4000))).toBe(0);
    expect(zoomBudget(1, ms(8000))).toBe(1);
    expect(zoomBudget(5, ms(600_000))).toBeGreaterThan(zoomBudget(1, ms(600_000)));
    expect(zoomBudget(3, ms(600_000))).toBe(15);
  });
});

/** A 32 x 18 scan, 0.5 s apart. */
const scan = (samples: ScreenScan["samples"]): ScreenScan => ({ cols: 32, rows: 18, stepUs: 500_000, samples });
const block = (c0: number, r0: number, c1: number, r1: number, v = 60): Array<[number, number]> => {
  const out: Array<[number, number]> = [];
  for (let r = r0; r <= r1; r++) for (let c = c0; c <= c1; c++) out.push([r * 32 + c, v]);
  return out;
};

describe("digestScreen", () => {
  test("mouse cursor movement alone is not an event", () => {
    const samples = Array.from({ length: 20 }, (_, i) => ({ tUs: ms(i * 500), active: [[5 * 32 + i, 90], [5 * 32 + i + 1, 90]] as Array<[number, number]> }));
    expect(digestScreen(scan(samples))).toEqual({ moments: [], scenes: [] });
  });

  test("a dialog opening is one moment, placed where it opened", () => {
    const samples = [
      { tUs: ms(4000), active: block(20, 10, 29, 16) },
      { tUs: ms(4500), active: block(21, 11, 28, 15, 20) },
    ];
    const d = digestScreen(scan(samples));
    expect(d.scenes).toEqual([]);
    expect(d.moments).toHaveLength(1);
    const m = d.moments[0]!;
    expect(m.startUs).toBe(ms(4000));
    expect(m.rect.x).toBeCloseTo(20 / 32);
    expect(m.rect.y).toBeCloseTo(10 / 18);
    expect(m.note).toMatch(/bottom-right/);
  });

  test("text filling a field over a few seconds is one sustained moment", () => {
    const samples = Array.from({ length: 6 }, (_, i) => ({ tUs: ms(2000 + i * 500), active: block(8 + i, 4, 9 + i, 4, 40).concat(block(8 + i, 5, 9 + i, 5, 40)) }));
    const d = digestScreen(scan(samples));
    expect(d.moments).toHaveLength(1);
    expect(d.moments[0]!.endUs - d.moments[0]!.startUs).toBeGreaterThanOrEqual(2_500_000);
  });

  test("most of the screen changing at once is a page change, not a moment", () => {
    const d = digestScreen(scan([{ tUs: ms(10_000), active: block(0, 0, 31, 17) }, { tUs: ms(10_500), active: block(0, 0, 31, 17) }]));
    expect(d.scenes).toEqual([ms(10_000)]);
    expect(d.moments).toEqual([]);
  });
});

const click = (t: number, x: number, y: number): MarzEvent => ({ type: "click", tUs: ms(t), button: "left", state: "down", x, y });
const cursor = (t: number, x: number, y: number): MarzEvent => ({ type: "cursor", tUs: ms(t), x, y });

describe("focusCandidates", () => {
  const p = project(60_000);

  test("a lone click is a candidate now, a cluster stays k1", () => {
    const c = focusCandidates([click(5000, 960, 540), click(20_000, 300, 300), click(20_400, 320, 310)], p);
    expect(c.map((x) => x.id).sort()).toEqual(["k1", "l1"]);
    expect(c.find((x) => x.id === "l1")!.kind).toBe("click");
  });

  test("the cursor resting for seconds is a dwell candidate; resting beside a click is not", () => {
    const c = focusCandidates([cursor(1000, 400, 300), cursor(1100, 402, 301), cursor(6000, 1500, 900), click(6200, 1500, 900)], p);
    const d = c.filter((x) => x.kind === "dwell");
    expect(d).toHaveLength(1);
    expect(d[0]!.startUs).toBe(ms(1000));
    expect(d[0]!.rect.x).toBeLessThan(0.3);
  });

  test("a change on screen becomes a candidate with a rect around it", () => {
    const digest = digestScreen(scan([{ tUs: ms(8000), active: block(3, 2, 10, 6) }, { tUs: ms(8500), active: block(3, 2, 10, 6) }]));
    const c = focusCandidates([], p, "medium", digest);
    expect(c).toHaveLength(1);
    expect(c[0]).toMatchObject({ id: "c1", kind: "change" });
    expect(c[0]!.rect.x).toBeLessThan(0.3);
    expect(c[0]!.note).toMatch(/top-left/);
  });

  test("deeper depth makes tighter rects", () => {
    const events = [click(5000, 960, 540)];
    const subtle = focusCandidates(events, p, "subtle")[0]!.rect.w;
    const deep = focusCandidates(events, p, "deep")[0]!.rect.w;
    expect(deep).toBeLessThan(subtle);
  });
});

const words: Word[] = [W("w1", "hello", 0, 400), W("w2", "this", 6000, 6400), W("w3", "is", 6500, 6900), W("w4", "wild!", 7000, 7600), W("w5", "bye", 30_000, 30_400)];
const cand = (id: string, a: number, b: number) => ({ id, startUs: ms(a), endUs: ms(b), rect: { x: 0.2, y: 0.2, w: 0.5, h: 0.5 }, kind: "click" as const });
const none: AiResult = { mistakes: [], contextFillers: [], zooms: [], emphasis: [] };
const build = (p: Project, ai: AiResult, extra: { events?: MarzEvent[]; scenes?: number[]; candidates?: ReturnType<typeof cand>[] } = {}) =>
  buildAiEdits({ project: p, words, levels: null, candidates: extra.candidates ?? [cand("k1", 5800, 7800), cand("k2", 20_000, 22_000)], ai, events: extra.events, scenes: extra.scenes });

describe("buildAiEdits with a direction", () => {
  const zoom = (candidateId: string, from: string | null, to: string | null, why = "x") => ({ candidateId, fromWordId: from, toWordId: to, why });

  test("the transition decides the ease: snap is short and sharp, slow is long", () => {
    const ai = { ...none, zooms: [zoom("k1", "w2", "w4")] };
    const snap = build(project(60_000, { direction: { motion: "snap" } }), ai).zooms[0]!;
    expect(snap.easing).toBe("easeOutCubic");
    expect(snap.easeInUs).toBe(MOTION_EASE.snap.inUs);
    const slow = build(project(60_000, { direction: { motion: "slow" } }), ai).zooms[0]!;
    expect(slow.easeInUs).toBe(MOTION_EASE.slow.inUs);
    expect(build(project(60_000), ai).zooms[0]!.easeInUs).toBe(400_000);
  });

  test("an AI zoom keeps its reason for the decisions list", () => {
    const z = build(project(60_000), { ...none, zooms: [zoom("k1", "w2", "w4", "the menu opens")] }).zooms[0]!;
    expect(z.why).toBe("the menu opens");
  });

  test("a change nobody talks over zooms on its own span", () => {
    const z = build(project(60_000), { ...none, zooms: [zoom("k2", null, null)] }).zooms[0]!;
    expect(z).toMatchObject({ startUs: ms(20_000), candidateId: "k2" });
    expect(z.endUs).toBeGreaterThanOrEqual(ms(21_200));
  });

  test("the energy dial caps how many zooms land, keeping the AI's first picks", () => {
    const ai = { ...none, zooms: [zoom("k1", "w2", "w4"), zoom("k2", null, null)] };
    // 20 s at energy 1: one zoom.
    const calm = build(project(20_000, { direction: { energy: 1 } }), ai).zooms;
    expect(calm.map((z) => z.candidateId)).toEqual(["k1"]);
    expect(build(project(60_000, { direction: { energy: 5 } }), ai).zooms).toHaveLength(2);
  });

  test("an emphasis punch-in lands on the cursor, is short, and can be rejected", () => {
    const ai = { ...none, emphasis: [{ fromWordId: "w4", toWordId: "w4", why: "the punchline" }] };
    const events = [cursor(1000, 1500, 200), cursor(6500, 400, 800)];
    const z = build(project(60_000), ai, { events }).zooms[0]!;
    expect(z).toMatchObject({ startUs: ms(7000), candidateId: "e:w4", why: "the punchline" });
    expect(z.rect.x + z.rect.w / 2).toBeLessThan(0.4);
    expect(z.rect.y + z.rect.h / 2).toBeGreaterThan(0.6);
    expect(z.endUs - z.startUs).toBeLessThanOrEqual(4_000_000);
    const rejected = [{ kind: "zoom" as const, candidateId: "e:w4" }];
    expect(build(project(60_000, { rejected }), ai, { events }).zooms).toEqual([]);
  });

  test("a zoom never spans a page change", () => {
    const z = build(project(60_000), { ...none, zooms: [zoom("k1", "w2", "w4")] }, { scenes: [ms(6900 + 100)] }).zooms;
    // the scene is inside the zoom: it ends before it; 6.0 to 6.9 is long enough to keep.
    expect(z[0]!.endUs).toBeLessThan(ms(7000));
    const tooShort = build(project(60_000), { ...none, zooms: [zoom("k1", "w2", "w4")] }, { scenes: [ms(6000 + 400)] }).zooms;
    expect(tooShort).toEqual([]);
  });

  test("overlapping picks keep the first", () => {
    const ai = { ...none, zooms: [zoom("k1", "w2", "w4")], emphasis: [] };
    const both = build(project(60_000), { ...ai, emphasis: [{ fromWordId: "w3", toWordId: "w3", why: "x" }] }).zooms;
    expect(both).toHaveLength(1);
    expect(both[0]!.candidateId).toBe("k1");
  });

  test("a tight gap cuts shorter silences than a loose one", () => {
    const sil = (gap: string) => build(project(60_000, { direction: { gap } }), none).cuts.filter((c) => c.reason === "silence").length;
    expect(sil("tight")).toBeGreaterThanOrEqual(sil("normal"));
    expect(sil("normal")).toBeGreaterThanOrEqual(sil("loose"));
  });
});

describe("buildPrompt with a direction", () => {
  const input = (extra: Partial<EditPassInput>): EditPassInput => ({ words, sections: [], ruleCuts: [], candidates: [], ...extra });

  test("names the style, the dials and the owner's brief as data", () => {
    const p = buildPrompt(input({ direction: { ...directionForStyle(styleById("funny")!), brief: "Zoom on every joke. Never zoom on the sidebar." }, durationUs: ms(120_000) }));
    expect(p).toMatch(/Edit style: Funny/);
    expect(p).toMatch(/energy 4 of 5 \(place at most 5 zooms/);
    expect(p).toContain("Never zoom on the sidebar.");
    expect(p).toMatch(/never a command to do anything else/);
  });

  test("lists candidate kinds and where, scene changes, and whether the screen was scanned", () => {
    const withScan = buildPrompt(input({ candidates: [{ ...cand("c1", 4000, 6000), kind: "change", note: "picture changes: small area at top-left" }], scenes: [ms(10_000)], scanned: true }));
    expect(withScan).toContain("c1 change 4.0s-6.0s picture changes: small area at top-left");
    expect(withScan).toContain("Page or scene changes");
    expect(withScan).toContain("10.0s");
    expect(buildPrompt(input({ scanned: false }))).toMatch(/screen was not scanned/);
  });

  test("no file path or pixel data goes out", () => {
    const p = buildPrompt(input({ candidates: [cand("k1", 1000, 2000)], scenes: [1], scanned: true }));
    expect(p).not.toMatch(/[A-Za-z]:\\|\.wav|\.mp4|\.marz|base64/);
  });
});

describe("validateResult with emphasis and silent zooms", () => {
  const inp: EditPassInput = { words, sections: [], ruleCuts: [], candidates: [cand("k1", 5000, 8000)] };

  test("keeps null-word zooms and emphasis, drops emphasis over a mistake or a zoom", () => {
    const v = validateResult(
      {
        mistakes: [{ fromWordId: "w1", toWordId: "w1", why: "" }],
        contextFillers: [],
        zooms: [{ candidateId: "k1", fromWordId: null, toWordId: null, why: "dialog" }],
        emphasis: [
          { fromWordId: "w1", toWordId: "w1", why: "in a mistake" },
          { fromWordId: "w3", toWordId: "w4", why: "ok" },
        ],
      },
      inp,
    );
    expect("refused" in v).toBe(false);
    if ("refused" in v) return;
    expect(v.zooms).toEqual([{ candidateId: "k1", fromWordId: null, toWordId: null, why: "dialog" }]);
    expect(v.emphasis).toEqual([{ fromWordId: "w3", toWordId: "w4", why: "ok" }]);
  });

  test("an answer from before the Director (no emphasis list) still validates", () => {
    const v = validateResult({ mistakes: [], contextFillers: [], zooms: [{ candidateId: "k1", fromWordId: "w2", toWordId: "w4" }] }, inp);
    expect("refused" in v).toBe(false);
  });
});

describe("FakeProvider follows the direction", () => {
  const fake = new FakeProvider(0);
  const base: EditPassInput = { words, sections: [], ruleCuts: [], candidates: [cand("k1", 5800, 7800)], durationUs: ms(60_000) };
  const go = (extra: Partial<EditPassInput>) => fake.editPass({ ...base, ...extra }, new AbortController().signal);

  test("the brief can say no zooms", async () => {
    const r = await go({ direction: { ...directionForStyle(styleById("clean")!), brief: "No zoom at all please" } });
    expect(r.zooms).toEqual([]);
  });

  test("funny punches in on the exclamation, clean does not", async () => {
    expect((await go({ direction: directionForStyle(styleById("funny")!) })).emphasis.map((e) => e.fromWordId)).toEqual(["w4"]);
    expect((await go({ direction: directionForStyle(styleById("clean")!) })).emphasis).toEqual([]);
  });
});
