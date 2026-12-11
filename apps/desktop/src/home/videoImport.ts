
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { create } from "zustand";

export type VideoSelection = { selectionId: number; name: string };
export type ImportedVideo = { dir: string; hasAudio: boolean };
export type ImportPhase = "checking" | "preparingVideo" | "preparingAudio" | "saving";
export type ImportProgress = { selectionId: number; phase: ImportPhase; percent?: number };

export interface VideoImportApi {
  pick(): Promise<VideoSelection | null>;
  start(selectionId: number): Promise<ImportedVideo | null>;
  cancel(selectionId: number): Promise<boolean>;
  onProgress(cb: (event: ImportProgress) => void): Promise<() => void>;
}

/** Called only from the desktop Home API. The browser has no import transport. */
export const desktopVideoImport: VideoImportApi = {
  pick: () => invoke("pick_import_video"),
  start: (selectionId) => invoke("import_video", { selectionId }),
  cancel: (selectionId) => invoke("cancel_video_import", { selectionId }),
  onProgress: (cb) => listen<ImportProgress>("video-import://progress", (event) => cb(event.payload)),
};

type ImportStatus =
  | { kind: "idle" }
  | { kind: "picking" }
  | { kind: "running"; file: VideoSelection; progress: ImportProgress; cancelling: boolean; cancelReady: boolean; cancelError?: string }
  | { kind: "cancelled"; file: VideoSelection }
  | { kind: "failed"; file: VideoSelection | null; error: string };

type ImportStore = {
  status: ImportStatus;
  choose: (api: VideoImportApi, open: (video: ImportedVideo) => void) => Promise<void>;
  retry: (api: VideoImportApi, open: (video: ImportedVideo) => void) => Promise<void>;
  cancel: (api: VideoImportApi) => Promise<void>;
  closeBanner: () => void;
};

const reason = (error: unknown) => error instanceof Error ? error.message : String(error);

export function createVideoImportStore() {
  return create<ImportStore>((set, get) => {
    let attempt = 0;
    const run = async (api: VideoImportApi, file: VideoSelection, open: (video: ImportedVideo) => void) => {
      const selectionId = file.selectionId;
      const currentAttempt = ++attempt;
      set({ status: { kind: "running", file, progress: { selectionId, phase: "checking" }, cancelling: false, cancelReady: false } });
      let unlisten: (() => void) | undefined;
      let imported: ImportedVideo | null;
      try {
        unlisten = await api.onProgress((progress) => {
          const status = get().status;
          if (currentAttempt === attempt && status.kind === "running" && status.file.selectionId === progress.selectionId) {
            set({ status: { ...status, progress } });
          }
        });
        const pending = api.start(selectionId);
        const status = get().status;
        if (status.kind === "running") set({ status: { ...status, cancelReady: true } });
        imported = await pending;
      } catch (error) {
        set({ status: { kind: "failed", file, error: reason(error) } });
        return;
      } finally {
        unlisten?.();
      }
      if (!imported) {
        set({ status: { kind: "cancelled", file } });
        return;
      }
      set({ status: { kind: "idle" } });
      open(imported);
    };

    return {
      status: { kind: "idle" },
      async choose(api, open) {
        const previous = get().status;
        if (previous.kind === "picking" || previous.kind === "running") return;
        set({ status: { kind: "picking" } });
        let file: VideoSelection | null;
        try {
          file = await api.pick();
        } catch (error) {
          const priorFile = previous.kind === "failed" || previous.kind === "cancelled" ? previous.file : null;
          set({ status: { kind: "failed", file: priorFile, error: reason(error) } });
          return;
        }
        if (file) await run(api, file, open);
        else set({ status: previous });
      },
      async retry(api, open) {
        const status = get().status;
        if ((status.kind === "failed" || status.kind === "cancelled") && status.file) await run(api, status.file, open);
        else if (status.kind === "failed") await get().choose(api, open);
      },
      async cancel(api) {
        const status = get().status;
        if (status.kind !== "running" || status.cancelling || !status.cancelReady) return;
        const id = status.file.selectionId;
        const currentAttempt = attempt;
        set({ status: { ...status, cancelling: true, cancelError: undefined } });
        const resume = (cancelError?: string) => {
          const current = get().status;
          if (currentAttempt === attempt && current.kind === "running" && current.file.selectionId === id) {
            set({ status: { ...current, cancelling: false, cancelError } });
          }
        };
        try {
          if (!(await api.cancel(id))) resume();
        } catch (error) {
          resume(reason(error));
        }
      },
      closeBanner() {
        const status = get().status;
        if (status.kind === "failed" || status.kind === "cancelled") set({ status: { kind: "idle" } });
      },
    };
  });
}

// Keep progress and cancellation available when the user leaves Home and comes back.
export const useVideoImport = createVideoImportStore();
