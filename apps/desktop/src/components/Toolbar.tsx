import { hasChecklist } from "@marz/format";
import { useEditorStore } from "../state/editorStore";
import { addCutAtPlayhead, addLayoutAtPlayhead, addZoomAtPlayhead, deleteSelection, runAutoZoom, toggleChecklist } from "../state/actions";
import { startAiPass } from "../ai/aiActions";
import { Icon, type IconName } from "./Icon";

function ToolButton(props: {
  icon: IconName;
  label: string;
  hotkey: string;
  onClick: () => void;
  disabled?: boolean;
  primary?: boolean;
  pressed?: boolean;
  tip?: string;
}) {
  return (
    <button
      type="button"
      onClick={props.onClick}
      disabled={props.disabled}
      aria-label={props.label}
      aria-keyshortcuts={props.hotkey}
      aria-pressed={props.pressed}
      data-tip={`${props.tip ?? props.label} / ${props.hotkey}`}
      className={`tool-button${props.primary || props.pressed ? " on" : ""}`}
    >
      <span className="lbl">
        <Icon name={props.icon} />
        {props.label}
      </span>
      <span className="hk">{props.hotkey}</span>
    </button>
  );
}

export function Toolbar() {
  const playing = useEditorStore((s) => s.playing);
  const togglePlay = useEditorStore((s) => s.togglePlay);
  const history = useEditorStore((s) => s.history)!;
  const project = useEditorStore((s) => s.project);
  const inspectorTab = useEditorStore((s) => s.inspectorTab);
  const selection = useEditorStore((s) => s.selection);
  const noEvents = useEditorStore((s) => s.events.length === 0);
  const undo = useEditorStore((s) => s.undo);
  const redo = useEditorStore((s) => s.redo);
  const aiRunning = useEditorStore((s) => s.ai.running || s.ai.ask !== null);

  return (
    <nav className="timeline-tools" aria-label="Timeline tools">
      <ToolButton icon={playing ? "pause" : "play"} label="Play / pause" hotkey="Space" onClick={togglePlay} primary />
      <ToolButton icon="cut" label="Add cut" hotkey="C" onClick={addCutAtPlayhead} />
      <ToolButton icon="zoomadd" label="Add zoom" hotkey="Z" onClick={addZoomAtPlayhead} />
      {project?.tracks.camera && <ToolButton icon="layout" label="Add layout" hotkey="L" onClick={addLayoutAtPlayhead} />}
      <ToolButton icon="auto" label="Auto zoom" hotkey="A" onClick={runAutoZoom} disabled={noEvents} />
      <ToolButton icon="ai" label="Edit with AI" hotkey="Shift+E" onClick={() => void startAiPass()} disabled={aiRunning}
        tip={aiRunning ? "AI edit is running" : undefined} />
      {project && hasChecklist(project) && (
        <ToolButton icon="list" label="Checklist" hotkey="K" onClick={toggleChecklist}
          pressed={inspectorTab === "checklist"} tip="Open checklist and marked moments" />
      )}
      <ToolButton icon="trash" label="Delete" hotkey="Del" onClick={deleteSelection} disabled={!selection || selection.kind === "word" || selection.kind === "camera"} />
      <ToolButton icon="undo" label="Undo" hotkey="Ctrl+Z" onClick={undo} disabled={!history.canUndo} />
      <ToolButton icon="redo" label="Redo" hotkey="Ctrl+Shift+Z" onClick={redo} disabled={!history.canRedo} />
    </nav>
  );
}
