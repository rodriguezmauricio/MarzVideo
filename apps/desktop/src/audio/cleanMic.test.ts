import { describe, expect, it } from "vitest";
import { cleanLine, previewMicFile, type CleanState } from "./cleanMic";

const ready: CleanState = { status: "ready", dir: "C:\\a.marz", file: "cache/mic.clean.wav" };

describe("previewMicFile", () => {
  it("plays the cleaned copy only when it is ready for this project and noise removal is on", () => {
    expect(previewMicFile(ready, "C:\\a.marz", "mic.wav", true)).toBe("cache/mic.clean.wav");
    expect(previewMicFile(ready, "C:\\a.marz", "mic.wav", false)).toBe("mic.wav");
    expect(previewMicFile(ready, "C:\\b.marz", "mic.wav", true)).toBe("mic.wav");
    expect(previewMicFile({ status: "cleaning", dir: "C:\\a.marz" }, "C:\\a.marz", "mic.wav", true)).toBe("mic.wav");
    expect(previewMicFile({ status: "browser" }, "demo", "mic.wav", true)).toBe("mic.wav");
  });
});

describe("cleanLine", () => {
  it("names each state in plain words", () => {
    expect(cleanLine(ready, true)).toBe("Mic cleaned. Preview plays it");
    expect(cleanLine({ status: "cleaning", dir: "x" }, true)).toBe("Cleaning mic sound");
    expect(cleanLine({ status: "browser" }, true)).toMatch(/original mic in the browser/);
    expect(cleanLine({ status: "failed", dir: "x", error: "e" }, true)).toMatch(/original/);
    expect(cleanLine(ready, false)).toBe("Preview and export use the original mic");
  });
});

import { cleanKey, speechRanges } from "./cleanMic";
import type { Project, Word } from "@marz/format";

describe("quiet typing speech", () => {
  const proj = (typing: boolean) =>
    ({ tracks: { mic: { file: "mic.wav", offsetUs: 100_000, volume: 1, muted: false } }, edits: { cuts: [], zooms: [], audio: { typing } } }) as unknown as Project;
  const words = [{ id: "w1", text: "oi", startUs: 1_000_000, endUs: 1_400_000 }] as unknown as Word[];
  it("gives the words in mic file time", () => {
    expect(speechRanges(proj(true), words)).toEqual([[900_000, 1_300_000]]);
  });
  it("gives nothing when it is off or there is no transcript", () => {
    expect(speechRanges(proj(false), words)).toBeNull();
    expect(speechRanges(proj(true), [])).toBeNull();
  });
  it("names a new copy when the speech changes", () => {
    const a = cleanKey({ denoise: true, speech: [[1, 2]] });
    expect(cleanKey({ denoise: true, speech: [[1, 3]] })).not.toBe(a);
    expect(cleanKey({ denoise: false, speech: [[1, 2]] })).not.toBe(a);
    expect(cleanKey({ denoise: true, speech: [[1, 2]] })).toBe(a);
  });
});
