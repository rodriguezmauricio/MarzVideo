import { aiDirection, aiEdits, type Project } from "@marz/format";

/** One thing the AI did, as a row in the Director's list. */
export type Decision = {
  /** The timeline id (cut id or zoom id). */
  id: string;
  kind: "cut" | "zoom";
  startUs: number;
  endUs: number;
  /** "Silence", "Um", "Mistake", "Zoom" or "Punch-in". */
  title: string;
  /** Why, in the AI's few words or the rule's. */
  detail: string;
  /** What it was triggered by: "click", "cursor rest", "screen change", "speech" (cuts and punch-ins). */
  because: string;
};

const CUT_TITLE = { silence: "Silence", filler: "Um", mistake: "Mistake" } as const;

const becauseZoom = (candidateId: string | undefined): string => {
  if (!candidateId) return "";
  if (candidateId.startsWith("e:")) return "speech";
  if (candidateId.startsWith("c")) return "screen change";
  if (candidateId.startsWith("d")) return "cursor rest";
  return "click";
};

/** Every AI cut and zoom of the project in time order. */
export function decisions(project: Project): Decision[] {
  const out: Decision[] = [];
  for (const c of project.edits.cuts) {
    if (c.origin !== "ai") continue;
    const why = (c as { why?: string }).why;
    out.push({ id: c.id, kind: "cut", startUs: c.startUs, endUs: c.endUs, title: CUT_TITLE[c.reason ?? "silence"], detail: why ?? "", because: "speech" });
  }
  for (const z of project.edits.zooms) {
    if (z.origin !== "ai") continue;
    const punch = z.candidateId?.startsWith("e:");
    out.push({ id: z.id, kind: "zoom", startUs: z.startUs, endUs: z.endUs, title: punch ? "Punch-in" : "Zoom", detail: z.why ?? "", because: becauseZoom(z.candidateId) });
  }
  return out.sort((a, b) => a.startUs - b.startUs || a.endUs - b.endUs);
}

/** "6 zooms, 23 cuts" and how many the owner removed. */
export function decisionSummary(project: Project): { zooms: number; cuts: number; removed: number } {
  const all = decisions(project);
  return { zooms: all.filter((d) => d.kind === "zoom").length, cuts: all.filter((d) => d.kind === "cut").length, removed: aiEdits(project).rejected.length };
}

/** The style or the brief changed since the last AI run: the dials above apply at once, these two need
 * the AI to read the take again. */
export function directionIsStale(project: Project): boolean {
  const last = aiEdits(project).lastRun;
  if (!last) return false;
  const now = aiDirection(project);
  const then = last.direction ? { ...aiDirection({ ...project, edits: { ...project.edits, ai: { ...aiEdits(project), direction: last.direction } } }) } : null;
  return !then || then.brief.trim() !== now.brief.trim() || then.style !== now.style;
}
