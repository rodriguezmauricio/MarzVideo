import { create } from "zustand";
import { isAiEdit, cameraScenes, checklistEdits, checklistItems, cursorSections, keyItems, EMPTY_ARCHIVE_STATE, mergePartEvents, parseArchiveState, partPath, projectParts, type ArchiveState, drawingStrokes, parseProject, verticalEdits, serializeProject, type CaptionPresetId, type MarzEvent, type Project, type Section, type Word } from "@marz/format";
import type { Levels } from "@marz/autoedit";
import type { AiStatus } from "../ai/runAiPass";
import { applyLook, History, importPartsLive, importLiveChecklist, importLiveCursor, importLiveDrawings, importLiveLayouts, importLiveKeys, type Command } from "@marz/timeline";
import { defaultLookFor } from "../looks/lookFile";
import { looksApi } from "../looks/looksApi";
import { createAutosave, type SaveStatus } from "../storage/autosave";
import type { ProjectStorage } from "../storage/types";
import { withMedia } from "../storage/withMedia";
import { loadEventsOrEmpty } from "./loadEvents";
import { readCaptureReport, type CaptureReport } from "../audio/captureReport";

export type InspectorTab = "edit" | "ai" | "transcript" | "checklist";

export type Selection = { kind: "zoom" | "cut" | "word" | "layout" | "cursor" | "key" | "drawing" | "frame" | "camera"; id: string } | null;

/** The AI pass as the editor shows it: status line, warning, the model download ask. */
export type AiUi = {
  running: boolean;
  status: AiStatus | null;
  warning: string | null;
  ask: "model" | null;
  downloadPct: number | null;
};
/** Comparison is for playback only. Editing and export read the stored project. */
export function previewProjectFor(project: Project, compareAi: boolean): Project {
  if (!compareAi) return project;
  return {
    ...project,
    edits: { ...project.edits, cuts: project.edits.cuts.filter((cut) => !isAiEdit(cut)), zooms: project.edits.zooms.filter((zoom) => !isAiEdit(zoom)) },
  };
}

export const IDLE_AI: AiUi = { running: false, status: null, warning: null, ask: null, downloadPct: null };

const PRESET_KEY = "marz.captionPreset";
/** The caption preset the preview showed last (M2 stored the look: "highlight" was the vertical one). */
const savedPreset = (): CaptionPresetId => {
  try {
    const v = localStorage.getItem(PRESET_KEY) ?? localStorage.getItem("marz.captionLook");
    return v === "vertical" || v === "highlight" ? "vertical" : "youtube";
  } catch {
    return "youtube";
  }
};

const AUTOSAVE_DELAY_MS = 2000;
let autosave: ReturnType<typeof createAutosave> | null = null;

/** Save any pending edit right now (before leaving the project or closing the window). True when
 *  everything is saved. */
export const flushAutosave = (): Promise<boolean> => autosave?.flush() ?? Promise.resolve(true);

type EditorState = {
  status: "idle" | "loading" | "ready" | "error";
  /** What the loading screen says ("Adding the new part..." while Record more joins the parts). */
  loadingText: string | null;
  /** Record more: where the part added on this open starts (the AI pass edits only from there). */
  newPartUs: number | null;
  error: string | null;
  /** Media URLs follow `archive.json` (proxies once the raw files are removed). */
  storage: ProjectStorage | null;
  /** The folder's own storage, without the proxy mapping. */
  baseStorage: ProjectStorage | null;
  /** `archive.json`: archive record, proxies, removed raw files. */
  archive: ArchiveState;
  /** New archive state (after a restore): media URLs switch at once. */
  setArchive: (archive: ArchiveState) => void;
  project: Project | null;
  events: MarzEvent[];
  history: History | null;
  micReport: CaptureReport | null;
  /** Playhead in SOURCE time (microseconds). The timeline shows source time with cuts as blocks. */
  playheadUs: number;
  playing: boolean;
  /** Shown to the user when the recording opened but something was missing (e.g. no events file). */
  warning: string | null;
  saveStatus: SaveStatus;
  selection: Selection;
  /** Transcript words with Whisper's words over silence dropped (captions and the AI pass use them). */
  words: Word[];
  sections: Section[];
  /** Mic loudness, for the rules and the pace slider (null: no mic or not read yet). */
  levels: Levels | null;
  /** Computer sound loudness, for silences when Listen is mic and computer (null: none or not read). */
  systemLevels: Levels | null;
  setSystemLevels: (levels: Levels | null) => void;
  /** The export preset whose caption style the preview shows: the one last picked in the Captions
   * block or the export panel. */
  captionPreset: CaptionPresetId;
  setCaptionPreset: (preset: CaptionPresetId) => void;
  /** Which inspector tab shows (Transcript only with a transcript, Checklist only with a checklist). */
  inspectorTab: InspectorTab;
  /** The Look block's last line after a save, apply or the default look (cleared by the next edit). */
  lookNote: string | null;
  setLookNote: (note: string | null) => void;
  setInspectorTab: (tab: InspectorTab) => void;
  /** The word being fixed in place in the Transcript panel. */
  transcriptEditing: string | null;
  setTranscriptEditing: (id: string | null) => void;
  /** The preview shows the smart vertical picture (and the Vertical lane shows). */
  verticalPreview: boolean;
  toggleVerticalPreview: () => void;
  compareAi: boolean;
  toggleAiComparison: () => void;
  ai: AiUi;
  setAi: (patch: Partial<AiUi>) => void;
  setTranscript: (words: Word[], sections: Section[], levels: Levels | null) => void;
  select: (sel: Selection) => void;
  /** Bumped by seek so the player knows a jump was requested, as opposed to a normal playback tick. */
  seekRequest: { us: number; n: number };
  load: (storage: ProjectStorage) => Promise<void>;
  play: () => void;
  pause: () => void;
  togglePlay: () => void;
  seek: (srcUs: number) => void;
  /** Used by the player each frame; does not request a seek. */
  tick: (srcUs: number) => void;
  apply: (command: Command) => void;
  undo: () => void;
  redo: () => void;
};

export const useEditorStore = create<EditorState>((set, get) => ({
  status: "idle",
  loadingText: null,
  newPartUs: null,
  error: null,
  storage: null,
  baseStorage: null,
  archive: EMPTY_ARCHIVE_STATE,
  setArchive: (archive) => {
    const base = get().baseStorage;
    set({ archive, storage: base ? withMedia(base, archive) : get().storage });
  },
  project: null,
  events: [],
  history: null,
  micReport: null,
  playheadUs: 0,
  playing: false,
  warning: null,
  saveStatus: "saved",
  selection: null,
  select: (selection) => set({ selection }),
  words: [],
  sections: [],
  levels: null,
  systemLevels: null,
  setSystemLevels: (systemLevels) => set({ systemLevels }),
  captionPreset: savedPreset(),
  setCaptionPreset: (captionPreset) => {
    try {
      localStorage.setItem(PRESET_KEY, captionPreset);
    } catch {
      /* the preset is a convenience */
    }
    set({ captionPreset });
  },
  lookNote: null,
  setLookNote: (lookNote) => set({ lookNote }),
  inspectorTab: "edit",
  setInspectorTab: (inspectorTab) => set({ inspectorTab }),
  transcriptEditing: null,
  setTranscriptEditing: (transcriptEditing) => set({ transcriptEditing }),
  verticalPreview: false,
  toggleVerticalPreview: () => {
    const on = !get().verticalPreview;
    // A Frame block selection only makes sense while its lane shows.
    set({ verticalPreview: on, ...(!on && get().selection?.kind === "frame" ? { selection: null } : {}) });
  },
  compareAi: false,
  toggleAiComparison: () => set((s) => ({
    compareAi: !s.compareAi,
    playing: false,
    // A selected zoom normally overlays its editing handles instead of showing the result.
    selection: s.selection?.kind === "zoom" ? null : s.selection,
  })),
  ai: IDLE_AI,
  setAi: (patch) => set({ ai: { ...get().ai, ...patch } }),
  setTranscript: (words, sections, levels) => set({ words, sections, levels }),
  seekRequest: { us: 0, n: 0 },

  async load(storage) {
    set({ status: "loading", error: null, loadingText: null, newPartUs: null, compareAi: false });
    try {
      // Record more (app only): adopt a part just recorded and join the parts before reading anything.
      let newPartUs: number | null = null;
      if (storage.prepareParts) {
        set({ loadingText: "Adding the new part..." });
        newPartUs = (await storage.prepareParts()).newPartUs;
      }
      const read = parseProject(JSON.parse(await storage.readText("project.json")));
      const parts = projectParts(read);
      const micReport = await readCaptureReport(storage, read);
      // Every part's own events.jsonl, moved onto the project's time (part 1 is the root file).
      const perPart = parts.length ? await Promise.all(parts.map((p) => loadEventsOrEmpty(() => storage.readText(partPath(p, "events.jsonl"))))) : [];
      const { events, warning } = parts.length
        ? { events: mergePartEvents(parts, perPart.map((x) => x.events)), warning: perPart[0]!.warning }
        : await loadEventsOrEmpty(() => storage.readText("events.jsonl"));
      // The first-open imports belong to part 1; later parts import their own stretch (`importPartsLive`).
      const first = parts.length > 1 ? events.filter((e) => e.tUs < parts[1]!.startUs) : events;
      // Optional: no archive.json (or an unreadable one) means the raw files are here.
      const archive = await storage.readText("archive.json").then((t) => parseArchiveState(JSON.parse(t)), () => EMPTY_ARCHIVE_STATE);
      // Layout hotkeys pressed while recording become Live layout blocks the first time the take
      // opens (not an undo step; saved with the next autosave). Live drawing strokes live hide cursor and logged shortcuts too.
      const imported = importPartsLive(events)(importLiveKeys(first)(importLiveCursor(first)(importLiveChecklist(first)(importLiveDrawings(first)(importLiveLayouts(first)(read))))));
      // The default look styles a fresh take the first time it opens (scene presets design), like the
      // live imports: part of the opened state, saved by the next autosave. Never blocks the open.
      const look = await looksApi()
        .get()
        .then((f) => defaultLookFor(f, read), () => null);
      const project = look ? applyLook(look)(imported) : imported;
      // The first open of a take with a checklist topic not covered shows the Checklist tab (the flag after Stop).
      const firstCheck = !checklistEdits(read).liveImported && checklistEdits(project).liveImported === true;
      const flagChecklist = firstCheck && checklistItems(project).some((i) => i.atUs === null);
      const history = new History(project);
      autosave = createAutosave(() => storage.writeProjectJson(serializeProject(history.current)), AUTOSAVE_DELAY_MS, (saveStatus) => set({ saveStatus }));
      history.subscribe(() => {
        const sel = get().selection;
        const p = history.current;
        const stillThere =
          !sel ||
          sel.kind === "word" ||
          (sel.kind === "camera" && !!p.tracks.camera) ||
          (sel.kind === "frame"
            ? verticalEdits(p).holds
            : sel.kind === "layout"
            ? cameraScenes(p)
            : sel.kind === "cursor"
              ? cursorSections(p)
              : sel.kind === "key"
              ? keyItems(p)
              : sel.kind === "drawing"
                ? drawingStrokes(p)
                : sel.kind === "zoom"
                  ? p.edits.zooms
                  : p.edits.cuts
          ).some((x) => x.id === sel.id);
        // The "AI edit: ..." line stays until the next edit.
        const ai = get().ai;
        const clearDone = ai.status?.step === "done" || ai.status?.step === "nothing";
        set({ project: p, selection: stillThere ? sel : null, lookNote: null, ...(clearDone && !ai.running ? { ai: { ...ai, status: null } } : {}) });
        autosave?.schedule();
      });
      set({
        status: "ready",
        loadingText: null,
        newPartUs,
        storage: withMedia(storage, archive),
        micReport,
        baseStorage: storage,
        archive,
        project,
        events,
        warning: warning ?? (project.source.origin === "import" && !project.tracks.mic ? "This video has no audio track." : null),
        saveStatus: "saved",
        history,
        // Record more: the playhead waits at the start of the part just added.
        playheadUs: newPartUs ?? 0,
        seekRequest: { us: newPartUs ?? 0, n: get().seekRequest.n + 1 },
        playing: false,
        selection: null,
        words: [],
        sections: [],
        levels: null,
        systemLevels: null,
        ai: IDLE_AI,
        inspectorTab: flagChecklist ? "checklist" : "edit",
        lookNote: look && project !== imported ? `Opened with ${look.name}, the default look.` : null,
      });
      if (project !== read) autosave.schedule();
    } catch (err) {
      set({ status: "error", loadingText: null, error: err instanceof Error ? err.message : String(err) });
    }
  },

  play: () => set({ playing: true }),
  pause: () => set({ playing: false }),
  togglePlay: () => set({ playing: !get().playing }),
  seek: (srcUs) => {
    const duration = get().project?.durationUs ?? 0;
    const us = Math.min(Math.max(0, Math.round(srcUs)), duration);
    set({ playheadUs: us, seekRequest: { us, n: get().seekRequest.n + 1 } });
  },
  tick: (srcUs) => set({ playheadUs: srcUs }),
  apply: (command) => get().history?.apply(command),
  undo: () => get().history?.undo(),
  redo: () => get().history?.redo(),
}));

if (import.meta.env?.DEV) (window as unknown as { __marz: typeof useEditorStore }).__marz = useEditorStore;
