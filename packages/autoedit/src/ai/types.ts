import type { AiDirection, Rect, Section, Word } from "@marz/format";
import type { CutSpan } from "../rules";

/** Where the AI may zoom: a spot the rules found from the events and the screen scan. The AI may pick
 * one as a zoom but never moves its rect. `kind` says what happened there: `click` (the speaker
 * clicked, ids `k#` for several clicks and `l#` for one), `dwell` (the cursor rested, `d#`),
 * `change` (the picture changed there, `c#`). `note` is plain words for the prompt and the list. */
export type ZoomCandidate = { id: string; startUs: number; endUs: number; rect: Rect; kind?: "click" | "dwell" | "change"; note?: string };

/** The owner's direction for one pass (style, dials, brief) as the prompt and the builder read it. */
export type { AiDirection } from "@marz/format";

/** What the AI provider answers, after validation. Word ids are transcript word ids. */
export type AiResult = {
  mistakes: Array<{ fromWordId: string; toWordId: string; why: string }>;
  contextFillers: string[];
  /** Ids of the words the zoom is about. Absent (null): the zoom spans its candidate (a silent change on screen). */
  zooms: Array<{ candidateId: string; fromWordId: string | null; toWordId: string | null; why?: string }>;
  /** Punch-ins on a moment of speech (a punchline, a key claim) with no screen spot behind it. */
  emphasis: Array<{ fromWordId: string; toWordId: string; why: string }>;
};

export type EditPassInput = {
  words: Word[];
  sections: Section[];
  ruleCuts: CutSpan[];
  candidates: ZoomCandidate[];
  /** The owner's direction. Absent: the clean style with default dials. */
  direction?: AiDirection;
  /** Times of page or scene changes from the screen scan (a zoom never spans one). */
  scenes?: number[];
  /** Whether a screen scan was done (the prompt then says there is no clicking to find, only changes). */
  scanned?: boolean;
  /** The recording length. */
  durationUs?: number;
};

export interface AiProvider {
  name: string;
  model: string;
  editPass(input: EditPassInput, signal: AbortSignal): Promise<AiResult>;
}

/** Why a provider gave no answer. `off`, `noKey`, `badKey` and `unreachable` come from the
 * swappable providers (src-tauri/src/provider.rs); the rest from Claude Code or the validator. */
export type AiErrorKind = "notInstalled" | "notSignedIn" | "usageLimit" | "badResult" | "failed" | "cancelled" | "off" | "noKey" | "badKey" | "unreachable";

/** A provider failure the editor shows as one sentence; the rest of the pass still applies. */
export class AiProviderError extends Error {
  constructor(
    readonly kind: AiErrorKind,
    message: string,
  ) {
    super(message);
    this.name = "AiProviderError";
  }
}

export const EMPTY_RESULT: AiResult = { mistakes: [], contextFillers: [], zooms: [], emphasis: [] };
