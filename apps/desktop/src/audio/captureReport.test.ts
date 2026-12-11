import { parseProject, type Project } from "@marz/format";
import { expect, test } from "vitest";
import type { ProjectStorage } from "../storage/types";
import { readCaptureReport } from "./captureReport";

const mic = { file: "mic.wav", offsetUs: 12_500, volume: 1, muted: false };
const base = parseProject({
  version: 1, id: "p", name: "test", createdAt: "2026-12-11T00:00:00Z", durationUs: 20_000_000,
  source: { width: 640, height: 360, fps: 30 }, output: { width: 640, height: 360, fps: 30 },
  tracks: { screen: { file: "screen.mp4", offsetUs: 0 }, mic },
});
const storage = (files: Record<string, string>): ProjectStorage => ({
  readText: async path => { if (!(path in files)) throw Error("missing"); return files[path]!; },
  writeProjectJson: async () => {}, fileUrl: path => path,
});
const name = "mic.diagnostics.json";
const padding = [{ startUs: 112_500, endUs: 132_500, kind: "gap" }];
const report = JSON.stringify({ version: 1, deviceLost: false, padding });

test("keeps the original source time, without adding the mic offset twice", async () => {
  expect(await readCaptureReport(storage({ [name]: report }), base)).toEqual({ gaps: padding, lost: false, partial: false });
});
test("distinguishes unmonitored recordings from a monitored take with no gaps", async () => {
  const examples: Record<string, string>[] = [{}, { [name]: "invalid" }, { [name]: JSON.stringify({ version: 2, padding }) }];
  for (const files of examples) {
    expect(await readCaptureReport(storage(files), base)).toBeNull();
  }
  const clean = JSON.stringify({ version: 1, deviceLost: true, padding: [] });
  expect(await readCaptureReport(storage({ [name]: clean }), base)).toEqual({ gaps: [], lost: true, partial: false });
});
test("moves a later monitored part onto the timeline when the first has no sidecar", async () => {
  const parts = ["", "parts/2.marz"].map((dir, i) => ({ dir, startUs: i * 10_000_000, durationUs: 10_000_000, tracks: { mic }, liveImported: true }));
  const project: Project = { ...base, parts };
  expect(await readCaptureReport(storage({ ["parts/2.marz/" + name]: report }), project)).toEqual({
    gaps: [{ startUs: 10_112_500, endUs: 10_132_500, kind: "gap" }], lost: false, partial: true,
  });
});
