import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { create } from "zustand";
import { isTauri } from "../platform";
import { flushAutosave } from "./editorStore";

export type Screen = "home" | "editor" | "settings" | "onboarding";

type AppState = {
  screen: Screen;
  /** The open project: a folder in the app, a sample name in the browser. */
  dir: string | null;
  /** Run the AI pass once when the editor opens (a recording that was just stopped, or `?ai=1`). */
  pendingAi: boolean;
  /** Bumped by every open, so opening the same folder again (after Record more) reloads it. */
  openSeq: number;
  openProject: (dir: string, opts?: { ai?: boolean }) => void;
  takePendingAi: () => boolean;
  goHome: () => Promise<void>;
  openSettings: () => void;
  /** The intro: on first start, or "Show the intro again" in Settings. */
  openOnboarding: () => void;
};

/** The app opens on Home. In a plain browser `/` keeps opening the editor (`?project=demo`), and
 *  `?home=fake` (or `?home=empty`) opens Home with fake rows for the design check. */
function initial(): Pick<AppState, "screen" | "dir"> {
  const params = new URLSearchParams(location.search);
  // `?settings=1` and `?onboarding=1` open those pages with fake data for the design check.
  if (params.has("settings")) return { screen: "settings", dir: null };
  if (params.has("onboarding")) return { screen: "onboarding", dir: null };
  if (isTauri() || params.has("home")) return { screen: "home", dir: null };
  return { screen: "editor", dir: params.get("project") ?? "demo" };
}

export const useAppStore = create<AppState>((set, get) => ({
  ...initial(),
  pendingAi: new URLSearchParams(location.search).get("ai") === "1",
  openSeq: 0,
  openProject: (dir, opts) => set({ screen: "editor", dir, pendingAi: !!opts?.ai, openSeq: get().openSeq + 1 }),
  takePendingAi: (): boolean => {
    const was = get().pendingAi;
    if (was) set({ pendingAi: false });
    return was;
  },
  async goHome() {
    // A failed save keeps the editor open: the strip shows "Save failed. Retrying..." and the
    // edit is retried; leaving now would drop it.
    if (!(await flushAutosave())) return;
    set({ screen: "home", dir: null });
  },
  openSettings: () => set({ screen: "settings", dir: null }),
  openOnboarding: () => set({ screen: "onboarding", dir: null }),
}));

/** In the app: the intro on the first start (settings.json `onboardingDone` false), before Home. */
export function showOnboardingOnce(): void {
  if (!isTauri()) return;
  void invoke<{ onboardingDone: boolean }>("settings_get").then(
    (v) => {
      if (!v.onboardingDone && useAppStore.getState().screen === "home") useAppStore.getState().openOnboarding();
    },
    () => undefined,
  );
}

/** In the app: a recording that was just stopped opens in the editor (Rust sends its folder,
 *  already allowed for the editor, as `recorder://open-project`). */
export function openStoppedRecordings(): void {
  if (!isTauri()) return;
  void listen<string>("recorder://open-project", async (e) => {
    await flushAutosave();
    useAppStore.getState().openProject(e.payload, { ai: true });
  });
}

/** In the app: closing the window saves the last edit first. Rust holds the close and sends
 *  `app://flush`; the page saves and asks Rust to close. If the save fails, the window stays while
 *  the retry runs; Rust closes it after 3 s either way (src-tauri/src/close.rs). */
export function saveBeforeClose(): void {
  if (!isTauri()) return;
  void listen("app://flush", async () => {
    if (await flushAutosave()) await invoke("close_main");
  });
}
