
import { describe, expect, test, vi } from "vitest";
import { createVideoImportStore, type ImportedVideo, type ImportProgress, type VideoImportApi } from "./videoImport";

const file = { selectionId: 7, name: "RPG test.mp4" };
const saved = { dir: "C:/Takes/RPG test.marz", hasAudio: true };

function pending<T>() {
  let resolve!: (value: T) => void;
  const result = new Promise<T>((done) => { resolve = done; });
  return { resolve, result };
}

function mock() {
  let showProgress: ((event: ImportProgress) => void) | undefined;
  const unlisten = vi.fn();
  const api = {
    pick: vi.fn<VideoImportApi["pick"]>().mockResolvedValue(file),
    start: vi.fn<VideoImportApi["start"]>(),
    cancel: vi.fn<VideoImportApi["cancel"]>().mockResolvedValue(true),
    onProgress: vi.fn<VideoImportApi["onProgress"]>().mockImplementation(async (cb) => {
      showProgress = cb;
      return unlisten;
    }),
  };
  return { api, unlisten, progress: (event: ImportProgress) => showProgress?.(event) };
}

describe("desktop video import", () => {
  test("opens the saved project once and only accepts progress for the active selection", async () => {
    const store = createVideoImportStore();
    const { api, progress, unlisten } = mock();
    const job = pending<ImportedVideo>();
    api.start.mockReturnValue(job.result);
    const open = vi.fn();
    const first = store.getState().choose(api, open);
    await store.getState().choose(api, open);
    await vi.waitFor(() => expect(api.start).toHaveBeenCalledWith(file.selectionId));
    expect(api.pick).toHaveBeenCalledTimes(1);

    progress({ selectionId: 20, phase: "saving" });
    expect(store.getState().status).toMatchObject({ kind: "running", progress: { phase: "checking" } });
    progress({ selectionId: file.selectionId, phase: "preparingAudio", percent: 64 });
    expect(store.getState().status).toMatchObject({ kind: "running", progress: { phase: "preparingAudio", percent: 64 } });

    job.resolve(saved);
    await first;
    expect(open).toHaveBeenCalledExactlyOnceWith(saved);
    expect(unlisten).toHaveBeenCalledTimes(1);
    expect(store.getState().status).toEqual({ kind: "idle" });
  });

  test("cancels without opening a project and retries the same selected file", async () => {
    const store = createVideoImportStore();
    const { api, unlisten } = mock();
    const job = pending<ImportedVideo | null>();
    api.start.mockReturnValueOnce(job.result).mockResolvedValueOnce(saved);
    const open = vi.fn();
    const first = store.getState().choose(api, open);
    await vi.waitFor(() => expect(api.start).toHaveBeenCalledWith(file.selectionId));
    await store.getState().cancel(api);
    expect(store.getState().status).toMatchObject({ kind: "running", cancelling: true });
    expect(api.cancel).toHaveBeenCalledExactlyOnceWith(file.selectionId);

    job.resolve(null);
    await first;
    expect(store.getState().status).toEqual({ kind: "cancelled", file });
    expect(open).not.toHaveBeenCalled();
    await store.getState().retry(api, open);
    expect(api.pick).toHaveBeenCalledTimes(1);
    expect(api.start).toHaveBeenCalledTimes(2);
    expect(unlisten).toHaveBeenCalledTimes(2);
    expect(open).toHaveBeenCalledExactlyOnceWith(saved);
  });

  test("preserves an import error and retry after cancelling a new file picker", async () => {
    const store = createVideoImportStore();
    const { api } = mock();
    api.start.mockRejectedValueOnce("The file is damaged.").mockResolvedValueOnce(saved);
    const open = vi.fn();
    await store.getState().choose(api, open);
    expect(store.getState().status).toEqual({ kind: "failed", file, error: "The file is damaged." });

    api.pick.mockResolvedValueOnce(null);
    await store.getState().choose(api, open);
    expect(api.start).toHaveBeenCalledTimes(1);
    expect(store.getState().status).toEqual({ kind: "failed", file, error: "The file is damaged." });
    await store.getState().retry(api, open);
    expect(open).toHaveBeenCalledExactlyOnceWith(saved);
  });
});
