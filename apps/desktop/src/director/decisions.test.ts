import { DEFAULT_AI_EDITS, parseProject } from "@marz/format";
import { describe, expect, test } from "vitest";
import { decisions, decisionSummary, directionIsStale } from "./decisions";

const zoom = (id: string, startUs: number, origin: string, extra: Record<string, unknown> = {}) => ({ id, startUs, endUs: startUs + 2_000_000, rect: { x: 0, y: 0, w: 0.5, h: 0.5 }, easeInUs: 0, easeOutUs: 0, easing: "linear", origin, ...extra });
const project = (ai: Record<string, unknown> = {}) =>
  parseProject({
    version: 1,
    id: "p",
    name: "t",
    createdAt: "2026-12-01T00:00:00Z",
    durationUs: 60_000_000,
    source: { width: 1920, height: 1080, fps: 30 },
    tracks: { screen: { file: "screen.mp4", offsetUs: 0 } },
    output: { width: 1920, height: 1080, fps: 30 },
    edits: {
      zooms: [zoom("z-mine", 1_000_000, "manual"), zoom("z-click", 9_000_000, "ai", { candidateId: "k2", why: "the menu" }), zoom("z-change", 5_000_000, "ai", { candidateId: "c1", why: "dialog opens" }), zoom("z-joke", 20_000_000, "ai", { candidateId: "e:w9", why: "punchline" })],
      cuts: [
        { id: "c-sil", startUs: 3_000_000, endUs: 4_400_000, origin: "ai", reason: "silence" },
        { id: "c-mis", startUs: 12_000_000, endUs: 13_000_000, origin: "ai", reason: "mistake", why: "restarted sentence" },
        { id: "c-mine", startUs: 15_000_000, endUs: 16_000_000, origin: "manual" },
      ],
      ai: { ...DEFAULT_AI_EDITS, ...ai },
    },
  });

describe("decisions", () => {
  test("lists only the AI's edits, in time order, with why and what triggered them", () => {
    const d = decisions(project());
    expect(d.map((x) => x.id)).toEqual(["c-sil", "z-change", "z-click", "c-mis", "z-joke"]);
    expect(d.find((x) => x.id === "z-change")).toMatchObject({ title: "Zoom", detail: "dialog opens", because: "screen change" });
    expect(d.find((x) => x.id === "z-joke")).toMatchObject({ title: "Punch-in", because: "speech" });
    expect(d.find((x) => x.id === "c-mis")).toMatchObject({ title: "Mistake", detail: "restarted sentence" });
  });

  test("counts zooms, cuts and what the owner removed", () => {
    expect(decisionSummary(project({ rejected: [{ kind: "zoom", candidateId: "k1" }] }))).toEqual({ zooms: 3, cuts: 2, removed: 1 });
  });

  test("a new brief or style since the last run is stale; a dial change is not", () => {
    const run = { at: "2026-12-01T00:00:00Z", provider: "claude-code", model: "sonnet", languages: ["en"], direction: { style: "clean", energy: 3, depth: "medium", motion: "smooth", gap: "normal", brief: "" } };
    expect(directionIsStale(project())).toBe(false);
    expect(directionIsStale(project({ lastRun: run, direction: { style: "clean", brief: "" } }))).toBe(false);
    expect(directionIsStale(project({ lastRun: run, direction: { style: "clean", energy: 5, brief: "" } }))).toBe(false);
    expect(directionIsStale(project({ lastRun: run, direction: { style: "funny", brief: "" } }))).toBe(true);
    expect(directionIsStale(project({ lastRun: run, direction: { style: "clean", brief: "zoom on the jokes" } }))).toBe(true);
  });
});
