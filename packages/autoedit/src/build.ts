import { aiDirection, aiEdits, type Cut, type CursorEvent, type MarzEvent, type Project, type RejectedAiEdit, type Word, type Zoom } from "@marz/format";
import { focusCandidates, rectAround } from "./activity";
import { GAP_US, MOTION_EASE, zoomBudget } from "./direction";
import type { AiResult, ZoomCandidate } from "./ai/types";
import type { Levels } from "./levels";
import { mergeSpans, ruleCuts, type CutSpan } from "./rules";
import { EMPTY_DIGEST, type ScreenDigest } from "./screen";

/** Every place the AI may zoom (clicks, cursor rests, changes seen on screen), ids stable for the
 * same events and scan. Depth comes from the Director dials unless given. */
export function zoomCandidates(events: MarzEvent[], project: Project, screen: ScreenDigest = EMPTY_DIGEST): ZoomCandidate[] {
  return focusCandidates(events, project, aiDirection(project).depth, screen);
}

export type BuildInput = {
  project: Project;
  words: Word[];
  levels: Levels | null;
  candidates: ZoomCandidate[];
  ai: AiResult | null;
  /** Spans to use instead of word rules (silences from levels when there is no transcript). */
  fallbackSpans?: CutSpan[];
  /** The recorded events: where the cursor was when a punch-in lands. */
  events?: MarzEvent[];
  /** Page or scene changes from the screen scan: no AI zoom spans one. */
  scenes?: number[];
};

const isRejected = (rejected: RejectedAiEdit[], s: CutSpan) =>
  rejected.some((r) => r.kind === "cut" && r.reason === s.reason && r.fromWordId === s.fromWordId && r.toWordId === s.toWordId);

/** A word range cut with the pace kept on both sides (like a filler): the words and the gaps to
 * the neighbouring words, minus the pace. */
function rangeSpan(words: Word[], fromIdx: number, toIdx: number, paceUs: number, durationUs: number, reason: CutSpan["reason"]): CutSpan {
  const a = words[fromIdx]!;
  const b = words[toIdx]!;
  const prev = words[fromIdx - 1];
  const next = words[toIdx + 1];
  return {
    startUs: Math.min(a.startUs, prev ? prev.endUs + paceUs : 0),
    endUs: Math.max(b.endUs, next ? next.startUs - paceUs : durationUs),
    reason,
    fromWordId: a.id,
    toWordId: b.id,
  };
}

/** Every AI edit for this project: rule cuts, the AI's mistakes and context fillers, and the zoom
 * candidates it picked. Respects `edits.ai.kinds`, `paceUs` and `rejected`. All `origin: "ai"`. */
export function buildAiEdits(input: BuildInput): { cuts: Cut[]; zooms: Zoom[] } {
  const { project, words, levels, candidates, ai } = input;
  const settings = aiEdits(project);
  const { kinds, paceUs, rejected } = settings;
  const dir = aiDirection(project);
  const durationUs = project.durationUs;
  const index = new Map(words.map((w, i) => [w.id, i]));

  const spans: CutSpan[] = (input.fallbackSpans ?? ruleCuts(words, levels, { silenceGapUs: GAP_US[dir.gap], paceUs, durationUs })).filter(
    (s) => (s.reason === "silence" ? kinds.silences : kinds.fillers),
  );

  if (ai) {
    if (kinds.mistakes)
      for (const m of ai.mistakes) {
        const a = index.get(m.fromWordId);
        const b = index.get(m.toWordId);
        if (a !== undefined && b !== undefined && a <= b) spans.push({ ...rangeSpan(words, a, b, paceUs, durationUs, "mistake"), why: m.why });
      }
    if (kinds.fillers)
      for (const id of ai.contextFillers) {
        const i = index.get(id);
        if (i !== undefined) spans.push(rangeSpan(words, i, i, paceUs, durationUs, "filler"));
      }
  }

  const cuts: Cut[] = mergeSpans(
    spans.filter((s) => !isRejected(rejected, s)),
    durationUs,
  )
    .filter((s) => !isRejected(rejected, s))
    .map((s) => ({
      id: `ai-${s.reason}-${s.fromWordId}-${s.toWordId}`,
      startUs: s.startUs,
      endUs: s.endUs,
      origin: "ai",
      reason: s.reason,
      fromWordId: s.fromWordId,
      toWordId: s.toWordId,
      ...(s.why ? { why: s.why } : {}),
    }));

  const zooms = ai && kinds.zooms ? buildZooms({ input, ai, index, dir, rejected, durationUs }) : [];
  return { cuts, zooms };
}

type ZoomPick = { id: string; candidateId: string; startUs: number; endUs: number; rect: Zoom["rect"]; why?: string; minUs: number };

/** The AI's zoom picks and punch-ins as project zooms: shaped by the transition, kept inside the
 * energy budget, never overlapping, never spanning a page change. */
function buildZooms(a: { input: BuildInput; ai: AiResult; index: Map<string, number>; dir: ReturnType<typeof aiDirection>; rejected: RejectedAiEdit[]; durationUs: number }): Zoom[] {
  const { input, ai, index, dir, rejected, durationUs } = a;
  const { project, words, candidates } = input;
  const byId = new Map(candidates.map((c) => [c.id, c]));
  const picks: ZoomPick[] = [];
  const taken = (id: string) => rejected.some((r) => r.kind === "zoom" && r.candidateId === id) || picks.some((p) => p.candidateId === id);

  for (const z of ai.zooms) {
    const c = byId.get(z.candidateId);
    if (!c || taken(c.id)) continue;
    let startUs: number;
    let endUs: number;
    if (z.fromWordId === null || z.toWordId === null) {
      startUs = c.startUs;
      endUs = c.endUs;
    } else {
      const i = index.get(z.fromWordId);
      const j = index.get(z.toWordId);
      if (i === undefined || j === undefined || i > j) continue;
      startUs = Math.max(0, words[i]!.startUs);
      endUs = words[j]!.endUs;
    }
    picks.push({ id: `ai-zoom-${c.id}`, candidateId: c.id, startUs, endUs, rect: c.rect, why: z.why || c.note, minUs: MIN_ZOOM_US });
  }

  const cursor = (input.events ?? []).filter((e): e is CursorEvent => e.type === "cursor").sort((x, y) => x.tUs - y.tUs);
  for (const e of ai.emphasis ?? []) {
    const i = index.get(e.fromWordId);
    const j = index.get(e.toWordId);
    const id = `e:${e.fromWordId}`;
    if (i === undefined || j === undefined || i > j || taken(id)) continue;
    const startUs = Math.max(0, words[i]!.startUs);
    const at = cursor.filter((c) => c.tUs <= startUs).pop() ?? cursor[0];
    const rect = rectAround(at ? at.x / project.source.width : 0.5, at ? at.y / project.source.height : 0.5, dir.depth, project);
    picks.push({ id: `ai-zoom-${id}`, candidateId: id, startUs, endUs: Math.min(words[j]!.endUs, startUs + MAX_PUNCH_US), rect, why: e.why || "emphasis", minUs: MIN_PUNCH_US });
  }

  const tr = MOTION_EASE[dir.motion];
  const scenes = [...(input.scenes ?? [])].sort((x, y) => x - y);
  const kept: Zoom[] = [];
  for (const p of picks.slice(0, zoomBudget(dir.energy, durationUs))) {
    const startUs = p.startUs;
    let endUs = Math.min(durationUs, Math.max(p.endUs, startUs + p.minUs));
    const scene = scenes.find((t) => t > startUs + SCENE_SLACK_US && t < endUs);
    if (scene !== undefined) endUs = scene - SCENE_SLACK_US / 3;
    if (endUs - startUs < MIN_KEPT_US) continue;
    if (kept.some((k) => startUs < k.endUs && k.startUs < endUs)) continue;
    const half = (endUs - startUs) / 2;
    kept.push({
      id: p.id,
      startUs,
      endUs,
      rect: p.rect,
      easeInUs: Math.min(tr.inUs, half),
      easeOutUs: Math.min(tr.outUs, half),
      easing: tr.easing,
      origin: "ai",
      candidateId: p.candidateId,
      ...(p.why ? { why: p.why } : {}),
    });
  }
  return kept.sort((x, y) => x.startUs - y.startUs);
}

/** An AI zoom shorter than this would only flash in and out. */
const MIN_ZOOM_US = 1_200_000;
/** A punch-in is short and sharp. */
const MIN_PUNCH_US = 900_000;
const MAX_PUNCH_US = 4_000_000;
/** A zoom cut short by a page change that ends up shorter than this is dropped. */
const MIN_KEPT_US = 700_000;
const SCENE_SLACK_US = 300_000;
