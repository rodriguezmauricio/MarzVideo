import { useEffect, useRef, useState } from "react";
import { lanesStore, readLanesView, writeLanesView } from "./state/lanesView";
import { ExportControl, ExportProgressLine, useExportDoneLine } from "./export/ExportStatus";
import { useExportStore } from "./export/exportStore";
import { Home } from "./home/Home";
import { Onboarding } from "./settings/Onboarding";
import { Settings } from "./settings/Settings";
import { Icon } from "./components/Icon";
import { Inspector } from "./components/Inspector";
import { Preview } from "./components/Preview";
import { mmss, mmsst } from "./components/timecode";
import { Timeline } from "./components/Timeline";
import { Toolbar } from "./components/Toolbar";
import { WarningBar } from "./components/WarningBar";
import { keptSegments } from "@marz/timeline";
import { refuseEmpty } from "./export/outputFrames";
import { addCursorBlockAtPlayhead, addCutAtPlayhead, addLayoutAtPlayhead, addZoomAtPlayhead, deleteSelection, runAutoZoom, toggleChecklist } from "./state/actions";
import { abortAiPass, answerModelAsk, loadTranscriptWords, startAiPass } from "./ai/aiActions";
import { statusText } from "./ai/runAiPass";
import { setCaptionStartAt } from "./captions/captionActions";
import { holdFrameHere } from "./vertical/verticalActions";
import { recordMore } from "./state/recordMore";
import { useAppStore } from "./state/appStore";
import { flushAutosave, useEditorStore } from "./state/editorStore";
import { ignoredRepeat } from "./state/hotkeys";
import { pickStorage } from "./storage/pickStorage";
import type { SaveStatus } from "./storage/autosave";

/** Top strip: the Vertical preview toggle (DESIGN-SYSTEM.md "Vertical preview"). */
function VerticalButton() {
  const on = useEditorStore((s) => s.verticalPreview);
  const toggle = useEditorStore((s) => s.toggleVerticalPreview);
  return (
    <button type="button" className={`strip-vert${on ? " on" : ""}`} aria-pressed={on} aria-keyshortcuts="V" data-tip="Vertical preview / V" onClick={toggle}>
      <Icon name="portrait" size={14} />
      Vertical preview
      <span className="hk">V</span>
    </button>
  );
}

/** Top strip: Record more (DESIGN-SYSTEM.md "Record more"): adds a new part to this project. */
function RecordMoreButton() {
  return (
    <button type="button" className="strip-vert" aria-keyshortcuts="R" data-tip="Record more / R" onClick={() => void recordMore()}>
      <Icon name="dot" size={14} />
      Record more
      <span className="hk">R</span>
    </button>
  );
}

/** Save status: three states (DESIGN-SYSTEM.md "Save status"). A pending debounced save counts as saving. */
function SaveState({ status }: { status: SaveStatus }) {
  if (status === "error")
    return (
      <span data-testid="save-status" className="save save-failed">
        <Icon name="alert" size={13} />
        Save failed. Retrying...
      </span>
    );
  const saved = status === "saved";
  return (
    <span data-testid="save-status" className={`save${saved ? "" : " save-pending"}`}>
      <i />
      {saved ? "All changes saved" : "Saving..."}
    </span>
  );
}

/** The AI pass in the save status slot (DESIGN-SYSTEM.md "AI pass"). */
function AiState() {
  const ai = useEditorStore((s) => s.ai);
  if (ai.downloadPct !== null)
    return (
      <span data-testid="ai-status" className="save save-pending">
        <i />
        Downloading the transcription model {Math.round(ai.downloadPct * 100)}%
      </span>
    );
  if (!ai.status) return null;
  const busy = ai.status.step === "transcribing" || ai.status.step === "editing";
  return (
    <span data-testid="ai-status" className={`save${busy ? " save-pending" : ""}`}>
      <i />
      {statusText(ai.status)}
    </span>
  );
}

/** The model download ask in the Warning bar. */
function ModelAsk() {
  return (
    <div className="warn" role="status">
      <Icon name="alert" size={13} />
      <b>Download the transcription model (550 MB)?</b>
      <button type="button" className="ask" onClick={() => void answerModelAsk(true)}>Download</button>
      <button type="button" className="ask" onClick={() => void answerModelAsk(false)}>Not now</button>
    </div>
  );
}

/** Raw files removed: the ask before an export from proxies (DESIGN-SYSTEM.md Export, "Proxy ask"). */
function ProxyAskBar() {
  const ask = useExportStore((s) => s.proxyAsk);
  const answer = useExportStore((s) => s.answerProxyAsk);
  if (!ask) return null;
  if (ask.restorePct !== null)
    return (
      <div className="warn" role="status">
        <Icon name="alert" size={13} />
        <b>Restoring the raw files {ask.restorePct}%</b>
      </div>
    );
  return (
    <div className="warn" role="status">
      <Icon name="alert" size={13} />
      {ask.error ? <b>{ask.error}</b> : (
        <>
          <b>Raw files removed.</b> This export uses the 720p proxies and looks softer.
        </>
      )}
      <button type="button" className="ask" onClick={() => void answer("restore")}>Restore from archive</button>
      <button type="button" className="ask" onClick={() => void answer("export")}>Export anyway</button>
      <button type="button" className="ask" onClick={() => void answer("cancel")}>Cancel</button>
    </div>
  );
}

/** Home or the editor (appStore). */
export function App() {
  const screen = useAppStore((s) => s.screen);
  const dir = useAppStore((s) => s.dir);
  const openSeq = useAppStore((s) => s.openSeq);
  if (screen === "settings") return <Settings />;
  if (screen === "onboarding") return <Onboarding />;
  // A new open of the same folder (Record more) mounts a fresh editor.
  return screen === "editor" && dir ? <Editor key={`${dir}#${openSeq}`} dir={dir} /> : <Home />;
}

/** "Projects": saves any pending edit, then goes back to Home. Faint while an export runs. */
function BackLink() {
  const goHome = useAppStore((s) => s.goHome);
  const busy = useExportStore((s) => s.phase === "picking" || s.phase === "exporting");
  return (
    <a
      className={busy ? "back off" : "back"}
      href="#"
      aria-disabled={busy || undefined}
      data-tip={busy ? "Cancel or wait for the export first" : undefined}
      onClick={(e) => {
        e.preventDefault();
        if (!busy) void goHome();
      }}
    >
      <Icon name="back" size={14} />
      Projects
    </a>
  );
}

/** Big timecode and the playline. Its own component so only it re-renders on every played frame. */
function Clock({ durationUs }: { durationUs: number }) {
  const playheadUs = useEditorStore((s) => s.playheadUs);
  return (
    <>
      <div className="timecode" aria-hidden="true">
        {mmss(playheadUs)}
      </div>
      <div className="playline" data-testid="clock">
        Playhead {mmsst(playheadUs)} / Length {mmsst(durationUs)}
      </div>
    </>
  );
}

function Editor({ dir }: { dir: string }) {
  const status = useEditorStore((s) => s.status);
  const error = useEditorStore((s) => s.error);
  const project = useEditorStore((s) => s.project);
  const load = useEditorStore((s) => s.load);
  const loadingText = useEditorStore((s) => s.loadingText);
  const warning = useEditorStore((s) => s.warning);
  const saveStatus = useEditorStore((s) => s.saveStatus);
  const exportFailure = useExportStore((s) => (s.phase === "failed" ? s.failure : null));
  const exportDone = useExportDoneLine();
  const proxyAsk = useExportStore((s) => s.proxyAsk !== null);
  const aiWarning = useEditorStore((s) => s.ai.warning);
  const aiAsk = useEditorStore((s) => s.ai.ask);
  const aiShown = useEditorStore((s) => s.ai.status !== null || s.ai.downloadPct !== null);
  // The timeline view, remembered per user (DESIGN-SYSTEM.md "Timeline", two views). G toggles it.
  const [lanesExpanded, setLanesState] = useState(() => readLanesView(lanesStore()));
  const toggleLanes = () =>
    setLanesState((v) => {
      writeLanesView(lanesStore(), !v);
      return !v;
    });
  const toggleLanesRef = useRef(toggleLanes);
  toggleLanesRef.current = toggleLanes;

  useEffect(() => {
    let live = true;
    void load(pickStorage(dir)).then(() => {
      if (!live || useEditorStore.getState().status !== "ready") return;
      // A recording that was just stopped (or ?ai=1 in the browser): run the AI pass once.
      if (useAppStore.getState().takePendingAi()) void startAiPass();
      else void loadTranscriptWords();
    });
    // Leaving the editor cancels a running export and AI pass (nothing is written).
    return () => {
      live = false;
      abortAiPass();
      useExportStore.getState().reset();
    };
  }, [load, dir]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const el = e.target as HTMLElement;
      if (e.defaultPrevented || ["INPUT", "TEXTAREA", "SELECT"].includes(el.tagName)) return;
      // Preserve Space for a keyboard-focused button. After a mouse seek, Space plays the clip.
      if (e.code === "Space" && el.matches("button:focus-visible")) return;
      const s = useEditorStore.getState();
      const mod = e.ctrlKey || e.metaKey;
      const ex = useExportStore.getState();
      // The open preset panel takes Enter, Esc and the arrows (DESIGN-SYSTEM.md "Export").
      if (!mod && !e.altKey && ex.key(e.code)) {
        e.preventDefault();
        return;
      }
      if (mod && e.code === "KeyE") {
        e.preventDefault();
        const p = s.project;
        if (p && !refuseEmpty(keptSegments(p.durationUs, p.edits.cuts))) ex.togglePanel();
        return;
      }
      if (mod && e.code === "KeyZ") {
        e.preventDefault();
        if (e.shiftKey) s.redo();
        else s.undo();
      } else if (mod && e.code === "KeyY") {
        e.preventDefault();
        s.redo();
      } else if (mod || e.altKey || ignoredRepeat(e)) {
        return;
      } else if (e.code === "Space") {
        e.preventDefault();
        s.togglePlay();
      } else if (e.code === "KeyZ") addZoomAtPlayhead();
      else if (e.code === "KeyC") addCutAtPlayhead();
      else if (e.code === "KeyL") addLayoutAtPlayhead();
      else if (e.code === "KeyH") addCursorBlockAtPlayhead();
      else if (e.code === "KeyA") runAutoZoom();
      else if (e.code === "KeyV") s.toggleVerticalPreview();
      else if (e.code === "KeyF") holdFrameHere();
      else if (e.code === "KeyG") toggleLanesRef.current();
      else if (e.code === "KeyR") void recordMore();
      else if (e.code === "KeyE" && e.shiftKey) void startAiPass();
      // Captions editor (DESIGN-SYSTEM.md Inspector, "Tabs" and "Transcript panel").
      else if (e.code === "KeyI") s.setInspectorTab(s.inspectorTab === "ai" ? "edit" : "ai");
      else if (e.code === "KeyT" && s.words.length > 0) s.setInspectorTab(s.inspectorTab === "transcript" ? "edit" : "transcript");
      else if (e.code === "KeyK") toggleChecklist();
      else if (e.code === "KeyS" && s.selection?.kind === "word") setCaptionStartAt(s.selection.id, true);
      else if (e.code === "KeyJ" && s.selection?.kind === "word") setCaptionStartAt(s.selection.id, false);
      else if (e.code === "Enter" && s.selection?.kind === "word" && s.inspectorTab === "transcript") {
        e.preventDefault();
        s.setTranscriptEditing(s.selection.id);
      }
      else if (e.code === "Delete" || e.code === "Backspace") deleteSelection();
      else if (e.code === "Escape") s.select(null);
    };
    const onUnload = () => void flushAutosave();
    window.addEventListener("keydown", onKey);
    window.addEventListener("beforeunload", onUnload);
    return () => {
      window.removeEventListener("keydown", onKey);
      window.removeEventListener("beforeunload", onUnload);
    };
  }, []);

  if (status === "error")
    return (
      <div className="msg">
        <BackLink />
        <div className="msg-error" role="alert">
          <Icon name="alert" size={13} />
          Could not open the project: {error}
        </div>
      </div>
    );
  if (status !== "ready" || !project) return <div className="msg">{loadingText ?? "Opening project..."}</div>;

  return (
    <div className={`app${lanesExpanded ? " expanded" : ""}`}>
      <div className="grid-lines" aria-hidden="true" />
      <header className="strip">
        <div className="strip-l">
          <BackLink />
          <span className="faint">/</span>
          <b className="proj">{project.name}</b>
          {exportDone ?? (aiShown ? <AiState /> : <SaveState status={saveStatus} />)}
        </div>
        <div className="strip-r">
          <span className="faint">
            {project.output.width} x {project.output.height} / {project.output.fps} fps
          </span>
          <RecordMoreButton />
          <VerticalButton />
          <ExportControl />
        </div>
        <ExportProgressLine />
      </header>
      {proxyAsk ? (
        <ProxyAskBar />
      ) : exportFailure ? (
        <WarningBar text={exportFailure} />
      ) : aiAsk === "model" ? (
        <ModelAsk />
      ) : (aiWarning ?? warning) ? (
        <WarningBar text={(aiWarning ?? warning)!} />
      ) : null}
      <main className="main">
        <Clock durationUs={project.durationUs} />
        <Preview />
        <Inspector compact={lanesExpanded} />
      </main>
      <Toolbar />
      <Timeline expanded={lanesExpanded} onToggleLanes={toggleLanes} />
    </div>
  );
}
