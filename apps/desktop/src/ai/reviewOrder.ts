import type { Cut, Project } from "@marz/format";

/** AI cuts in time order: the review queue walks them one by one. */
export function aiCutsInOrder(project: Project): Cut[] {
  return project.edits.cuts.filter((c) => c.origin === "ai").sort((a, b) => a.startUs - b.startUs);
}

/** The cut the queue opens on: the first one that ends after the playhead, else the first. */
export function startIndex(cuts: Cut[], playheadUs: number): number {
  const i = cuts.findIndex((c) => c.endUs > playheadUs);
  return i < 0 ? 0 : i;
}
