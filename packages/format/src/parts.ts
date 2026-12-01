// Record more (docs/superpowers/specs/2026-11-30-record-more-design.md): a project made of parts.
// `parts` is optional in project.json; missing means one part (the project root). Read tolerantly:
// an entry this build cannot read is left out of the list (the raw value stays on disk).
import type { MarzEvent } from "./events";
import type { Project } from "./project";
import type { Section, Transcript, Word } from "./transcript";

export type PartTrack = { file: string; offsetUs: number };
export type Part = {
  /** The part's folder: "" is the project root, later parts are "parts/N.marz". */
  dir: string;
  /** Where the part's own time 0 lands on the project's time. */
  startUs: number;
  durationUs: number;
  tracks: { screen?: PartTrack; mic?: PartTrack; system?: PartTrack; camera?: PartTrack };
  /** The part's live marks became blocks (parts after the first; part 1 uses the per-project flags). */
  liveImported: boolean;
};

const isObj = (v: unknown): v is Record<string, unknown> => !!v && typeof v === "object" && !Array.isArray(v);
const isInt = (v: unknown): v is number => typeof v === "number" && Number.isInteger(v);
/** "" or "parts/<digits>.marz": nothing else is ever read. */
export const PART_DIR = /^(|parts\/[1-9][0-9]{0,3}\.marz)$/;

const track = (v: unknown): PartTrack | undefined =>
  isObj(v) && typeof v.file === "string" && isInt(v.offsetUs) ? { file: v.file, offsetUs: v.offsetUs } : undefined;

function readPart(v: unknown): Part | null {
  if (!isObj(v) || typeof v.dir !== "string" || !PART_DIR.test(v.dir) || !isInt(v.startUs) || !isInt(v.durationUs) || v.durationUs <= 0) return null;
  const t = isObj(v.tracks) ? v.tracks : {};
  const tracks: Part["tracks"] = {};
  for (const k of ["screen", "mic", "system", "camera"] as const) {
    const tr = track(t[k]);
    if (tr) tracks[k] = tr;
  }
  return { dir: v.dir, startUs: v.startUs, durationUs: v.durationUs, tracks, liveImported: v.liveImported === true };
}

/** The project's parts in time order (at least two), or [] for a one-part project. */
export function projectParts(p: Project): Part[] {
  const raw = (p as { parts?: unknown }).parts;
  if (!Array.isArray(raw)) return [];
  const list = raw.map(readPart).filter((x): x is Part => x !== null).sort((a, b) => a.startUs - b.startUs);
  return list.length >= 2 ? list : [];
}

/** Part number (1-based) of each part start after the first, for the timeline markers. */
export function partStarts(p: Project): { n: number; startUs: number }[] {
  return projectParts(p)
    .map((x, i) => ({ n: i + 1, startUs: Math.max(0, x.startUs) }))
    .slice(1);
}

/** A part's file path in the project folder. */
export const partPath = (part: Pick<Part, "dir">, file: string): string => (part.dir ? `${part.dir}/${file}` : file);

/** The word id prefix of part `n` (1-based): none for part 1, so its caption fixes and AI cuts stay. */
export const partWordPrefix = (n: number): string => (n <= 1 ? "" : `p${n}-`);

/** Move a part's events onto the project's time: `tUs`, a drawing's press time and a checklist tick's time. */
export function shiftEvents(events: MarzEvent[], byUs: number): MarzEvent[] {
  if (byUs === 0) return events;
  return events.map((e) => {
    const s = { ...e, tUs: e.tUs + byUs } as MarzEvent;
    if (s.type === "draw" && s.op === "add") return { ...s, startUs: s.startUs + byUs };
    if (s.type === "checklist" && s.op === "tick") return { ...s, atUs: s.atUs + byUs };
    return s;
  });
}

/** The parts' events on the project's time, in time order. `perPart[i]` belongs to `parts[i]`. */
export function mergePartEvents(parts: Part[], perPart: MarzEvent[][]): MarzEvent[] {
  return parts.flatMap((part, i) => shiftEvents(perPart[i] ?? [], part.startUs)).sort((a, b) => a.tUs - b.tUs);
}

/** The parts' transcripts as one (null where a part has none). Times shifted, part N's word ids prefixed
 *  `pN-`, the mic stamp of part 1 kept (the editor does not read it). Null when no part has one. */
export function mergePartTranscripts(parts: Part[], perPart: (Transcript | null)[]): Transcript | null {
  const first = perPart.find((t): t is Transcript => !!t);
  if (!first) return null;
  const words: Word[] = [];
  const sections: Section[] = [];
  parts.forEach((part, i) => {
    const t = perPart[i];
    if (!t) return;
    const pre = partWordPrefix(i + 1);
    const by = part.startUs;
    for (const w of t.words) words.push({ ...w, id: pre + w.id, startUs: w.startUs + by, endUs: w.endUs + by });
    for (const s of t.sections) sections.push({ ...s, startUs: s.startUs + by, endUs: s.endUs + by });
  });
  words.sort((a, b) => a.startUs - b.startUs);
  sections.sort((a, b) => a.startUs - b.startUs);
  return { ...first, words, sections };
}
