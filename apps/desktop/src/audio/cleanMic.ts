import { invoke } from "@tauri-apps/api/core";
import { create } from "zustand";
import { audioEdits, usesCleanMic, type Project, type Word } from "@marz/format";
import { isTauri } from "../platform";

/** The cleaned mic copy for the open project (design `2026-11-19-audio-cleanup-design.md`): noise
 * removal and quiet typing. `browser`: a plain browser cannot make it, the preview plays `mic.wav`.
 * `key` names what the copy was made with, so a new transcript or a switch makes a new copy. */
export type CleanState =
  | { status: "idle" }
  | { status: "browser" }
  | { status: "cleaning"; dir: string; key?: string }
  | { status: "ready"; dir: string; file: string; key?: string }
  | { status: "failed"; dir: string; error: string; key?: string };

export const useCleanMic = create<{ state: CleanState }>(() => ({ state: { status: "idle" } }));

const set = (state: CleanState) => useCleanMic.setState({ state });

/** What the cleaned copy is made with. `speech` in mic file time, microseconds; null = no typing gate. */
export type CleanOpts = { denoise: boolean; speech: Array<[number, number]> | null };

/** Speech ranges for quiet typing: the transcript's words in mic file time. Null when quiet typing is
 * off or there is no transcript (never quiet a take whose speech is unknown). */
export function speechRanges(project: Project, words: Word[]): Array<[number, number]> | null {
  const mic = project.tracks.mic;
  if (!mic || !audioEdits(project).typing || words.length === 0) return null;
  const off = mic.offsetUs;
  return words.map((w) => [Math.max(0, Math.round(w.startUs - off)), Math.max(0, Math.round(w.endUs - off))]);
}

export function cleanOpts(project: Project, words: Word[]): CleanOpts {
  return { denoise: audioEdits(project).denoise, speech: speechRanges(project, words) };
}

/** A short name for the options: cheap to compare on every render. */
export function cleanKey(o: CleanOpts): string {
  let h = 2166136261;
  for (const [a, b] of o.speech ?? []) {
    h = Math.imul(h ^ a, 16777619) >>> 0;
    h = Math.imul(h ^ b, 16777619) >>> 0;
  }
  return `${o.denoise ? "n" : "-"}${o.speech ? `t${o.speech.length}.${h.toString(36)}` : ""}`;
}

let running: { dir: string; key: string; job: Promise<string | null> } | null = null;

/** Make (or find) the cleaned copy for `dir`. Resolves with its path relative to the project, or null
 * when it cannot be made (browser, no mic, FFmpeg failed). Calls for the same folder and options
 * share one run. */
export function ensureCleanMic(dir: string, micFile: string, opts: CleanOpts = { denoise: true, speech: null }): Promise<string | null> {
  if (!isTauri()) {
    set({ status: "browser" });
    return Promise.resolve(null);
  }
  const key = cleanKey(opts);
  const cur = useCleanMic.getState().state;
  if (cur.status === "ready" && cur.dir === dir && cur.key === key) return Promise.resolve(cur.file);
  if (running && running.dir === dir && running.key === key) return running.job;
  set({ status: "cleaning", dir, key });
  const job = invoke<string>("audio_clean_mic", { projectDir: dir, micFile, denoise: opts.denoise, speech: opts.speech })
    .then((file) => {
      if (running?.job === job || !running) set({ status: "ready", dir, file, key });
      return file;
    })
    .catch((e: unknown) => {
      console.warn("[audio] mic cleanup failed", e);
      if (running?.job === job || !running) set({ status: "failed", dir, error: String(e), key });
      return null;
    })
    .finally(() => {
      if (running?.job === job) running = null;
    });
  running = { dir, key, job };
  return job;
}

/** Whether the export should read the cleaned copy: noise removal or quiet typing on, a mic that is
 * heard, and the copy made. Makes the copy first when needed. */
export async function cleanMicForExport(project: Project, dir: string, words: Word[] = []): Promise<boolean> {
  const mic = project.tracks.mic;
  if (!mic || mic.muted || !usesCleanMic(audioEdits(project))) return false;
  return (await ensureCleanMic(dir, mic.file, cleanOpts(project, words))) !== null;
}

/** The file the preview should play for the mic: the cleaned copy when it is ready for `dir` and the
 * cleanup is on, else the raw mic. */
export function previewMicFile(state: CleanState, dir: string | null, micFile: string, cleanOn: boolean): string {
  return cleanOn && state.status === "ready" && state.dir === dir ? state.file : micFile;
}

/** One line for the inspector under the noise and typing switches. */
export function cleanLine(state: CleanState, cleanOn: boolean, source = "mic"): string {
  if (!cleanOn) return "Preview and export use the original " + source;
  switch (state.status) {
    case "browser":
      return "Plays the original " + source + " in the browser. The app cleans it";
    case "cleaning":
      return "Cleaning " + (source === "mic" ? "mic sound" : source);
    case "ready":
      return (source === "mic" ? "Mic" : "File audio") + " cleaned. Preview plays it";
    case "failed":
      return "Could not clean the " + source + ". Export uses the original";
    default:
      return "Cleans when the project opens";
  }
}
