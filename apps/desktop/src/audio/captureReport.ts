import { partPath, projectParts, type Project } from "@marz/format";
import type { ProjectStorage } from "../storage/types";

type CaptureGap = { startUs: number; endUs: number; kind: "gap" | "tail" };
export type CaptureReport = { gaps: CaptureGap[]; lost: boolean; partial: boolean };

/** Sidecar times already include the mic offset. Only the part start is added here. */
export async function readCaptureReport(storage: ProjectStorage, project: Project): Promise<CaptureReport | null> {
  const parts = projectParts(project);
  const sources = parts.length ? parts.filter(p => p.tracks.mic) :
    project.tracks.mic && project.source.origin !== "import" ? [{ dir: "", startUs: 0, durationUs: project.durationUs }] : [];
  const reports = await Promise.all(sources.map(async part => {
    try {
      const report = JSON.parse(await storage.readText(partPath(part, "mic.diagnostics.json")));
      if (report?.version !== 1 || typeof report.deviceLost !== "boolean" || !Array.isArray(report.padding)) return null;
      const gaps: CaptureGap[] = [];
      for (const gap of report.padding) {
        if (!gap || (gap.kind !== "gap" && gap.kind !== "tail") ||
            !Number.isSafeInteger(gap.startUs) || !Number.isSafeInteger(gap.endUs) || gap.endUs <= gap.startUs) return null;
        const startUs = Math.max(0, gap.startUs) + part.startUs;
        const endUs = Math.min(part.durationUs, gap.endUs) + part.startUs;
        if (startUs < endUs) gaps.push({ startUs, endUs, kind: gap.kind });
      }
      return { lost: report.deviceLost === true, gaps };
    } catch {
      return null;
    }
  }));
  if (!reports.some(Boolean)) return null;
  return {
    gaps: reports.flatMap(r => r?.gaps ?? []).sort((a, b) => a.startUs - b.startUs),
    lost: reports.some(r => r?.lost),
    partial: reports.some(r => !r),
  };
}
