import { invoke } from "@tauri-apps/api/core";
import { abortAiPass } from "../ai/aiActions";
import { useExportStore } from "../export/exportStore";
import { isTauri } from "../platform";
import { useAppStore } from "./appStore";
import { flushAutosave, useEditorStore } from "./editorStore";

export const NEEDS_APP = "Recording needs the app.";
export const RAW_REMOVED = "Restore the raw files first. Record more joins them with the new part.";

/** Record more (R, the strip button): save, then open the recorder with the last setup. The stop adds
 *  the recording to this project as a new part and the editor opens again on it
 *  (docs/superpowers/specs/2026-11-30-record-more-design.md). */
export async function recordMore(): Promise<void> {
  const dir = useAppStore.getState().dir;
  const s = useEditorStore.getState();
  if (!dir || s.status !== "ready") return;
  const ex = useExportStore.getState().phase;
  if (ex === "picking" || ex === "exporting") return;
  if (!isTauri()) {
    useEditorStore.setState({ warning: NEEDS_APP });
    return;
  }
  // Part 1's raw files are joined with the new part: they must be here.
  if (s.archive.removed.length > 0) {
    useEditorStore.setState({ warning: RAW_REMOVED });
    return;
  }
  s.pause();
  // Nothing may save over project.json while the new part is added: save now, stop the AI pass.
  if (!(await flushAutosave())) return;
  abortAiPass();
  try {
    await invoke("open_recorder", { appendTo: dir });
  } catch (e) {
    useEditorStore.setState({ warning: e instanceof Error ? e.message : String(e) });
  }
}
