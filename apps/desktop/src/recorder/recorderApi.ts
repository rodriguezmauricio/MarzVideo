// The recorder windows talk to the Tauri shell through this. `?fake` gives a browser-only version
// with sample data for design checks (no Tauri, nothing persisted).
import { invoke } from "@tauri-apps/api/core";
import { emitTo, listen } from "@tauri-apps/api/event";
import type { LiveWord } from "@marz/autoedit";
import { desktopMicTest, fakeMicTest, type MicTestApi } from "./micTest";
import type { NormRect, PxRect } from "./regionMath";
import type { Monitor, RecordOptions } from "./recorderStore";

export type Mic = { id: string; name: string; default: boolean };
/** `recorder://state` from Rust (recording.rs `RecState`). `activePreset` is a session id ("p1"). */
export type RecState = {
  recording: boolean;
  paused: boolean;
  muted: boolean;
  mic: boolean;
  activePreset: string | null;
  recUs: number;
  drawing: boolean;
  /** The cursor is hidden in the video from now on (live hide cursor). The real cursor stays. */
  cursorHidden: boolean;
  /** The picture has the cursor in it, so it cannot be hidden (never today: the capture leaves it out). */
  cursorBaked: boolean;
  /** The AI checklist topics and their ticks (empty: no checklist). */
  checklist: CheckItem[];
  /** Why topics cannot tick by listening ("No microphone"), or null. */
  checklistNote: string | null;
  /** An "All day" recording (missing from older shells: false). */
  allDay?: boolean;
  /** The never-record rule keeping it paused now ("bank"), or null. */
  pausedFor?: string | null;
  /** Hide all: every recorder visual is hidden and the bar is one dot (screen only). */
  uiHidden: boolean;
};
/** One checklist topic (checklist.rs `CheckItem`); `atUs` is recording time, null while open. */
export type CheckItem = { id: string; text: string; atUs: number | null; by: string | null };
export const IDLE: RecState = { recording: false, paused: false, muted: false, mic: false, activePreset: null, recUs: 0, drawing: false, cursorHidden: false, cursorBaked: false, checklist: [], checklistNote: null, uiHidden: false };
/** Which corner of the dot window the dot sits in (recorder.rs `DotSide`): its tooltip grows away from it. */
export type DotSide = { right: boolean; bottom: boolean };
/** A finished live stroke as the engine logs it: points and width in physical pixels from the monitor's top-left. */
export type LiveStroke = { tool: string; color: string; width: number; points: [number, number][]; text?: string };
/** One live drawing change (recording.rs `DrawOpDto`). */
export type DrawOp = { op: "add"; id: string; agoUs: number; stroke: LiveStroke } | { op: "remove"; id: string } | { op: "clear" };
export type Camera = { id: string; name: string };
export type BarInfo = { mics: Mic[]; cameras: Camera[]; ffmpeg: boolean };

export const NO_MIC = "No microphone found. Recording without sound.";
export const NO_FFMPEG = "FFmpeg is missing. Install it or set MARZ_FFMPEG.";
export const CAMERA_BUSY = "This camera is used by another app. Close it or pick another camera.";
export const CAMERA_FAILED = "The camera did not start. Pick another camera or turn it off.";
export const REGION_TOO_SMALL = "Region is too small. Drag at least 64 x 64.";

export interface RecorderApi {
  fake: boolean;
  monitor: Monitor;
  micTest: MicTestApi;
  info(): Promise<BarInfo>;
  /** Null when the region is fine, else the sentence to show (from the engine's normalize_region). */
  checkRegion(r: PxRect): Promise<string | null>;
  startMeter(micId: string | null): Promise<void>;
  onLevel(cb: (level: number) => void): () => void;
  /** CSS pixels; sent to Rust as physical pixels with the page's own pixel ratio. */
  fitBar(w: number, h: number, barTop: number, recording: boolean): Promise<void>;
  /** Hide all: size the bar window to the dot (`dot` square, CSS pixels) at its place; `right` and
   *  `bottom` are the default margins from the monitor's bottom-right corner. */
  fitDot(w: number, h: number, dot: number, right: number, bottom: number): Promise<DotSide>;
  /** Ask the bar to record (from the overlay's key, or the global hotkey through Rust). */
  requestRecord(): void;
  onRecordRequest(cb: () => void): () => void;
  /** Resolves once the engine reports Recording (the state event comes first). */
  record(opts: RecordOptions): Promise<void>;
  close(): Promise<void>;
  /** The state now (a window that opens or reloads mid-recording). */
  state(): Promise<RecState>;
  onState(cb: (s: RecState) => void): () => void;
  /** A warning sentence for the error line; the recording continues. */
  onWarning(cb: (text: string) => void): () => void;
  /** The recording stopped on an engine error; the bar returns to the setup with the sentence. */
  onFailed(cb: (text: string) => void): () => void;
  pause(): Promise<void>;
  resume(): Promise<void>;
  setMuted(muted: boolean): Promise<void>;
  /** A session preset id ("p1"), or null to zoom out. */
  zoom(presetId: string | null): Promise<void>;
  /** Move or resize a preset while recording (session id, rect normalized to the source). */
  setPresetRect(presetId: string, rect: NormRect): Promise<void>;
  /** Where the overlay takes the mouse (its controls, CSS pixels; sent as physical pixels);
   * `grab` takes the whole screen. */
  hits(rects: PxRect[], grab: boolean): void;
  /** Enter (true), leave (false) or toggle (undefined) draw mode while recording (Ctrl+Shift+D). */
  toggleDraw(on?: boolean): Promise<void>;
  /** Hide (true), show (false) or toggle the cursor in the video (a `cursorHidden` line; the real cursor stays). */
  toggleCursor(hidden?: boolean): Promise<void>;
  /** Hide (true), show (false) or toggle every recorder visual on screen (Hide all, Ctrl+Shift+A). */
  hideAll(hidden?: boolean): Promise<void>;
  /** Log a live drawing change (engine side: only in draw mode). */
  drawOp(op: DrawOp): void;
  /** Start dragging the bar window (a press on its empty parts). */
  dragBar(): void;
  /** Tick a checklist topic (null: the next open one) at a recording time (null: now). */
  checklistTick(id: string | null, atUs: number | null, by: "auto" | "ai" | "hand"): Promise<void>;
  /** Ask Claude Code which topics a transcript covered (text only). Rejects with `{ kind }`. */
  checklistAi(prompt: string, schema: string): Promise<string>;
  /** Words from the live transcription (overlay window). */
  onChecklistWords(cb: (words: LiveWord[]) => void): () => void;
  /** Stop: Rust closes the recorder and opens the project in the main window. */
  stop(): Promise<void>;
  /** Bar to overlay: show (true) or release (false) the setup camera preview. Resolves once the
   *  overlay let the camera go (or after a second), so the engine can open it. */
  cameraPreview(on: boolean): Promise<void>;
  /** Overlay side of `cameraPreview`; call `released` once the camera is closed. */
  onCameraPreview(cb: (on: boolean, released: () => void) => void): () => void;
  /** Overlay to bar: the preview's error sentence, or null when it shows. */
  cameraError(text: string | null): void;
  onCameraError(cb: (text: string | null) => void): () => void;
}

/** How long the bar waits for the overlay to release the camera before recording anyway. */
const RELEASE_WAIT_MS = 1000;

const params = () => new URLSearchParams(window.location.search);
export const isFake = () => params().has("fake");

function message(err: unknown): string {
  return typeof err === "string" ? err : err instanceof Error ? err.message : String(err);
}

function tauriApi(): RecorderApi {
  const given = (window as unknown as { __MARZ_MONITOR__?: Monitor }).__MARZ_MONITOR__;
  if (!given) throw new Error("The recorder window opened without its monitor.");
  // The page's own pixel ratio, not the monitor's scale: WebView2 also applies the Windows text
  // size (Accessibility > Text size), so at 100% display scale with 125% text a CSS pixel is 1.25
  // physical pixels. With the monitor's 1.0 the region was drawn 25% too large and the bar clipped.
  const monitor: Monitor = { ...given, scale: window.devicePixelRatio || given.scale };
  const px = (v: number) => v * monitor.scale;
  const unlistenLater = (p: Promise<() => void>) => () => void p.then((u) => u());
  return {
    fake: false,
    monitor,
    micTest: desktopMicTest,
    info: () => invoke<BarInfo>("recorder_setup"),
    checkRegion: (rect) =>
      invoke("check_region", { rect: { x: Math.round(rect.x), y: Math.round(rect.y), w: Math.round(rect.w), h: Math.round(rect.h) } })
        .then(() => null)
        .catch(message),
    startMeter: (micId) => invoke<void>("start_mic_meter", { micId }),
    onLevel: (cb) => unlistenLater(listen<number>("recorder://level", (e) => cb(e.payload))),
    fitBar: (w, h, barTop, recording) => invoke<void>("fit_bar", { w: px(w), h: px(h), barTop: px(barTop), recording }),
    fitDot: (w, h, dot, right, bottom) => invoke<DotSide>("fit_dot", { w: px(w), h: px(h), dot: px(dot), right: px(right), bottom: px(bottom) }),
    requestRecord: () => void emitTo("bar", "recorder://record").catch(() => undefined),
    onRecordRequest: (cb) => unlistenLater(listen("recorder://record", () => cb())),
    record: (opts) => invoke<void>("start_recording", { opts }),
    close: () => invoke<void>("close_recorder"),
    state: () => invoke<RecState>("recording_state"),
    onState: (cb) => unlistenLater(listen<RecState>("recorder://state", (e) => cb(e.payload))),
    onWarning: (cb) => unlistenLater(listen<string>("recorder://warning", (e) => cb(e.payload))),
    onFailed: (cb) => unlistenLater(listen<string>("recorder://failed", (e) => cb(e.payload))),
    pause: () => invoke<void>("pause_recording"),
    resume: () => invoke<void>("resume_recording"),
    setMuted: (muted) => invoke<void>("set_mic_muted", { muted }),
    zoom: (presetId) => invoke<void>("trigger_zoom", { presetId }),
    setPresetRect: (presetId, rect) => invoke<void>("set_preset_rect", { presetId, rect }),
    hits: (rects, grab) =>
      void invoke("overlay_hits", { rects: rects.map((r) => ({ x: px(r.x), y: px(r.y), w: px(r.w), h: px(r.h) })), grab }).catch(() => undefined),
    dragBar: () => void invoke("drag_bar").catch(() => undefined),
    checklistTick: (id, atUs, by) => invoke<void>("checklist_tick", { id, atUs, by }),
    checklistAi: (prompt, schema) => invoke<string>("checklist_ai", { prompt, schema }),
    onChecklistWords: (cb) => unlistenLater(listen<{ words: LiveWord[] }>("checklist://words", (e) => cb(e.payload.words))),
    toggleDraw: (on) => invoke<void>("toggle_draw", { on: on ?? null }),
    toggleCursor: (hidden) => invoke<void>("toggle_cursor", { hidden: hidden ?? null }),
    hideAll: (hidden) => invoke<void>("toggle_hide_all", { hidden: hidden ?? null }),
    drawOp: (op) => void invoke("draw_op", { op }).catch(() => undefined),
    stop: () => invoke<string>("stop_recording").then(() => undefined),
    cameraPreview: (on) =>
      new Promise<void>((resolve) => {
        if (on) {
          void emitTo("overlay", "recorder://camera-preview", true).catch(() => undefined);
          return resolve();
        }
        const done = listen("recorder://camera-released", () => finish());
        const timer = window.setTimeout(() => finish(), RELEASE_WAIT_MS);
        let over = false;
        function finish() {
          if (over) return;
          over = true;
          window.clearTimeout(timer);
          void done.then((u) => u());
          resolve();
        }
        void done.then(() => emitTo("overlay", "recorder://camera-preview", false)).catch(() => finish());
      }),
    onCameraPreview: (cb) =>
      unlistenLater(
        listen<boolean>("recorder://camera-preview", (e) => cb(e.payload, () => void emitTo("bar", "recorder://camera-released").catch(() => undefined))),
      ),
    cameraError: (text) => void emitTo("bar", "recorder://camera-error", text).catch(() => undefined),
    onCameraError: (cb) => unlistenLater(listen<string | null>("recorder://camera-error", (e) => cb(e.payload))),
  };
}

/** Sample monitor: 1440 x 900 CSS at 200%, so the chip reads the mockup's "1920 x 1080". */
export const FAKE_MONITOR: Monitor = { index: 0, name: "Fake display", x: 0, y: 0, width: 2880, height: 1800, scale: 2 };

/** Fake recording state (`?fake&state=recording`): the mockup's 02:41 with "Cart total" live. */
const FAKE_RECORDING: RecState = {
  recording: true,
  paused: false,
  muted: false,
  mic: true,
  activePreset: "p1",
  recUs: 161_000_000,
  drawing: false,
  cursorHidden: false,
  cursorBaked: false,
  checklist: [],
  checklistNote: null,
  uiHidden: false,
};

/** `?fake&state=recording&checklist`: two topics ticked, two open (`&note=` sets the note). */
export const FAKE_CHECKLIST: CheckItem[] = [
  { id: "c1", text: "Pricing page", atUs: 38_100_000, by: "auto" },
  { id: "c2", text: "Refunds and cancellations", atUs: 96_400_000, by: "ai" },
  { id: "c3", text: "Show the export button", atUs: null, by: null },
  { id: "c4", text: "Annual plan discount for teams with more than ten seats", atUs: null, by: null },
];

function fakeApi(): RecorderApi {
  const p = params();
  const error = p.get("error");
  const record = new EventTarget();
  // `?fake&state=recording&draw` starts in draw mode (design check of the tool strip); `&hidden` with the
  // cursor hidden, `&baked` with a cursor in the picture, `&pausedfor=bank` paused by All day's never-record list,
  // `&hideall` with Hide all on (the overlay empty, the bar one dot; `&side=tl` puts the dot top-left).
  const pausedFor = p.get("pausedfor");
  let rec: RecState =
    p.get("state") === "recording"
      ? { ...FAKE_RECORDING, drawing: p.has("draw"), cursorHidden: p.has("hidden"), cursorBaked: p.has("baked"), checklist: p.has("checklist") ? FAKE_CHECKLIST : [], checklistNote: p.get("note"), allDay: pausedFor !== null, pausedFor, paused: pausedFor !== null || FAKE_RECORDING.paused || p.has("paused"), uiHidden: p.has("hideall") }
      : IDLE;
  const states = new EventTarget();
  const set = async (patch: Partial<RecState>) => {
    rec = { ...rec, ...patch };
    states.dispatchEvent(new Event("state"));
  };
  return {
    fake: true,
    monitor: FAKE_MONITOR,
    micTest: fakeMicTest(p.get("micTest")),
    info: async () => ({
      mics: error === "mic" ? [] : [{ id: "usb", name: "Studio mic (USB)", default: true }, { id: "array", name: "Microphone array", default: false }],
      cameras: error === "nocamera" ? [] : [{ id: "cam", name: "Integrated Webcam" }],
      ffmpeg: error !== "ffmpeg",
    }),
    checkRegion: async (r) => (r.w < 64 || r.h < 64 ? REGION_TOO_SMALL : null),
    startMeter: async () => undefined,
    onLevel: (cb) => {
      // Setup: -30 dB, half the meter. Recording: -34 dB, 6 of 14 bars, as in the mockups.
      cb(rec.recording ? 0.02 : 0.0316);
      return () => undefined;
    },
    fitBar: async () => undefined,
    fitDot: async () => ({ right: p.get("side") !== "tl", bottom: p.get("side") !== "tl" }),
    requestRecord: () => void record.dispatchEvent(new Event("record")),
    onRecordRequest: (cb) => {
      record.addEventListener("record", cb);
      return () => record.removeEventListener("record", cb);
    },
    record: () => new Promise<void>(() => undefined), // stays at "Starting..."
    close: async () => undefined,
    state: async () => rec,
    onState: (cb) => {
      const h = () => cb(rec);
      states.addEventListener("state", h);
      return () => states.removeEventListener("state", h);
    },
    onWarning: (cb) => {
      if (error === "warning") cb("Hotkey Ctrl+1 is taken by another app");
      return () => undefined;
    },
    onFailed: () => () => undefined,
    pause: () => set({ paused: true }),
    resume: () => set({ paused: false }),
    setMuted: (muted) => set({ muted }),
    zoom: (presetId) => set({ activePreset: presetId }),
    setPresetRect: async () => undefined,
    hits: () => undefined,
    dragBar: () => undefined,
    checklistTick: async (id) => {
      const at = rec.checklist.find((i) => (id === null ? i.atUs === null : i.id === id && i.atUs === null));
      if (at) await set({ checklist: rec.checklist.map((i) => (i === at ? { ...i, atUs: rec.recUs, by: "hand" } : i)) });
    },
    checklistAi: () => Promise.reject({ kind: "notInstalled" }),
    onChecklistWords: () => () => undefined,
    toggleDraw: (on) => set({ drawing: on ?? !rec.drawing }),
    toggleCursor: (hidden) => (rec.cursorBaked ? Promise.resolve() : set({ cursorHidden: hidden ?? !rec.cursorHidden })),
    hideAll: (hidden) => {
      const h = hidden ?? !rec.uiHidden;
      return set(h ? { uiHidden: true, drawing: false } : { uiHidden: false });
    },
    drawOp: () => undefined,
    stop: async () => undefined,
    cameraPreview: async () => undefined,
    onCameraPreview: () => () => undefined,
    cameraError: () => undefined,
    onCameraError: (cb) => {
      if (error === "camerabusy") cb(CAMERA_BUSY);
      return () => undefined;
    },
  };
}

let api: RecorderApi | null = null;
export function recorderApi(): RecorderApi {
  api ??= isFake() ? fakeApi() : tauriApi();
  return api;
}
