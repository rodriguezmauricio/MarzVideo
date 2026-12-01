import { useEffect, useState } from "react";
import { EDIT_STYLES, styleOf } from "@marz/autoedit";
import { AI_DEPTHS, AI_GAPS, AI_MOTIONS, aiDirection, aiEdits, type AiDirection, type Project } from "@marz/format";
import { removeCut, removeZoom } from "@marz/timeline";
import { pickStyle, restoreRemoved, setDirection, setKind, setPace, startAiPass } from "../ai/aiActions";
import { statusText } from "../ai/runAiPass";
import { Icon } from "../components/Icon";
import { Toggle } from "../components/Inspector";
import { count, mmsst, seconds1 } from "../components/timecode";
import { useEditorStore } from "../state/editorStore";
import { decisions, decisionSummary, directionIsStale, type Decision } from "./decisions";
import "./director.css";

// design-check-ignore: HTMLElement.blur() drops keyboard focus; it is not a visual blur
const leaveField = (el: HTMLElement) => el.blur();

const EXAMPLES = [
  "Zoom on every click.",
  "Keep the jokes, cut the dead air.",
  "Leave the sidebar alone.",
  "Zoom in when I type.",
  "Cut harder.",
] as const;

const LABEL = {
  depth: { subtle: "Subtle", medium: "Medium", deep: "Deep" },
  motion: { smooth: "Smooth", snap: "Snap", slow: "Slow" },
  gap: { tight: "Tight", normal: "Normal", loose: "Loose" },
} as const;

/** A segmented row with the Motion row's control. */
function Dial<T extends string | number>(props: { label: string; value: T; options: readonly { id: T; text: string }[]; onPick: (v: T) => void; tip?: string }) {
  return (
    <div className="irow k34 dir-dial" data-tip={props.tip}>
      <span>{props.label}</span>
      <span className="seg seg-4" role="radiogroup" aria-label={props.label}>
        {props.options.map((o) => (
          <button key={String(o.id)} type="button" role="radio" aria-checked={props.value === o.id} className={props.value === o.id ? "on" : ""} onClick={() => props.value !== o.id && props.onPick(o.id)}>
            {o.text}
          </button>
        ))}
      </span>
    </div>
  );
}

const opts = <T extends string>(ids: readonly T[], names: Record<T, string>) => ids.map((id) => ({ id, text: names[id] }));

/** One thing the AI did: jump to it, edit it by hand, or remove it (a removed one stays removed on a rerun). */
function Row({ d }: { d: Decision }) {
  const apply = useEditorStore((s) => s.apply);
  const seek = useEditorStore((s) => s.seek);
  const select = useEditorStore((s) => s.select);
  const setTab = useEditorStore((s) => s.setInspectorTab);
  const selected = useEditorStore((s) => s.selection?.id === d.id);
  const go = () => {
    select({ kind: d.kind, id: d.id });
    seek(d.startUs);
  };
  return (
    <div className={`dir-row${selected ? " on" : ""}`}>
      <button type="button" className="dir-main" onClick={go} aria-label={`Go to ${d.title} at ${mmsst(d.startUs)}`}>
        <span className="dir-time">{mmsst(d.startUs)}</span>
        <span className="dir-what">
          <span className="dir-title">
            {d.title}
            {d.because && <span className="mut dir-because"> {d.because}</span>}
          </span>
          <span className="mut dir-detail">
            {d.detail ? `${d.detail}, ` : ""}
            {seconds1(d.endUs - d.startUs)}
          </span>
        </span>
      </button>
      <span className="dir-acts">
        <button
          type="button"
          className="ce-link"
          onClick={() => {
            go();
            setTab("edit");
          }}
        >
          Edit
        </button>
        <button type="button" className="ce-link" onClick={() => apply(d.kind === "zoom" ? removeZoom(d.id) : removeCut(d.id))}>
          Remove
        </button>
      </span>
    </div>
  );
}

type Filter = "zooms" | "cuts" | "all";
const LIST_MAX = 80;

/** The Director (DESIGN-SYSTEM.md Inspector, "Director tab"): how the AI edits and what it did. */
export function DirectorPanel({ project }: { project: Project }) {
  const ai = aiEdits(project);
  const dir = aiDirection(project);
  const style = styleOf(dir, ai.paceUs);
  const running = useEditorStore((s) => s.ai.running);
  const status = useEditorStore((s) => s.ai.status);
  const [brief, setBrief] = useState(dir.brief);
  const [filter, setFilter] = useState<Filter>("zooms");
  useEffect(() => setBrief(dir.brief), [dir.brief]);
  const [shownPace, setShownPace] = useState(ai.paceUs);
  useEffect(() => setShownPace(ai.paceUs), [ai.paceUs]);

  const commitBrief = (text: string) => {
    if (text.trim() !== dir.brief.trim()) setDirection({ brief: text.trim() });
  };
  const addExample = (t: string) => {
    const next = `${brief.trim()}${brief.trim() ? " " : ""}${t}`;
    setBrief(next);
    commitBrief(next);
  };

  const stale = directionIsStale(project);
  const all = decisions(project);
  const summary = decisionSummary(project);
  const rows = all.filter((d) => filter === "all" || (filter === "zooms" ? d.kind === "zoom" : d.kind === "cut"));
  const ran = !!ai.lastRun;
  const busy = running && status ? statusText(status) : running ? "Starting" : null;

  return (
    <div className="insp-scroll insp-dir">
      <h2 className="insp-title">Director</h2>
      <div className="mut insp-sub">Pick a style, say what you want, then edit.</div>

      <div className="btns dir-run">
        <button type="button" className="fb dir-go" disabled={running} onClick={() => void startAiPass()} aria-keyshortcuts="Shift+E">
          <Icon name="ai" size={14} />
          {busy ?? (ran ? "Edit again" : "Edit with AI")}
          {!busy && <span className="fb-key dir-key">Shift+E</span>}
        </button>
      </div>
      <div className="insp-last dir-state">
        {stale ? "Style or direction changed. Edit again to apply it." : ran ? "The dials below apply at once. Ctrl+Z undoes any change." : "Edits silences, ums, mistakes and zooms from what you said and what happened on screen."}
      </div>

      <div className="dir-block">
        <div className="mut insp-sec">Style</div>
        <div className="dir-styles" role="radiogroup" aria-label="Edit style">
          {EDIT_STYLES.map((s) => (
            <button key={s.id} type="button" role="radio" aria-checked={style === s.id} className={`dir-style${style === s.id ? " on" : ""}`} onClick={() => style !== s.id && pickStyle(s.id)}>
              <span className="dir-sname">{s.label}</span>
            </button>
          ))}
        </div>
        <div className="insp-last">{style === "custom" ? "Custom. You moved a dial away from the style." : EDIT_STYLES.find((s) => s.id === style)?.blurb}</div>
      </div>

      <div className="dir-block">
        <div className="mut insp-sec">Your direction</div>
        <textarea
          className="dir-brief"
          rows={4}
          maxLength={1200}
          spellCheck
          placeholder="Say what you want, in your own words."
          aria-label="Your direction for the AI"
          value={brief}
          onChange={(e) => setBrief(e.currentTarget.value)}
          onBlur={(e) => commitBrief(e.currentTarget.value)}
          onKeyDown={(e) => {
            if (e.key === "Escape") {
              setBrief(dir.brief);
              leaveField(e.currentTarget);
            }
          }}
        />
        <div className="dir-ex">
          {EXAMPLES.map((t) => (
            <button key={t} type="button" className="ce-link" onClick={() => addExample(t)}>
              {t}
            </button>
          ))}
        </div>
        <div className="insp-last">The AI reads this with the style. Your words win where they differ.</div>
      </div>

      <div className="dir-block">
        <div className="mut insp-sec">Feel</div>
        <Dial label="Energy" value={dir.energy} options={([1, 2, 3, 4, 5] as const).map((n) => ({ id: n, text: String(n) }))} onPick={(energy) => setDirection({ energy: energy as AiDirection["energy"] })} tip="How many zooms and punch-ins. 1 is almost none, 5 is on every beat." />
        <Dial label="Zoom depth" value={dir.depth} options={opts(AI_DEPTHS, LABEL.depth)} onPick={(depth) => setDirection({ depth })} />
        <Dial label="Transitions" value={dir.motion} options={opts(AI_MOTIONS, LABEL.motion)} onPick={(motion) => setDirection({ motion })} tip="How a zoom moves: Smooth eases, Snap hits fast, Slow glides." />
        <Dial label="Cut silences" value={dir.gap} options={opts(AI_GAPS, LABEL.gap)} onPick={(gap) => setDirection({ gap })} tip="Tight cuts pauses from 0.5 s, Loose only from 1.3 s." />
        <div className="irow">
          <span>Pace</span>
          <span className="pace">
            Tight
            <input
              key={ai.paceUs}
              type="range"
              min={80}
              max={600}
              step={10}
              defaultValue={Math.round(ai.paceUs / 1000)}
              aria-label="Pace"
              onChange={(e) => setShownPace(Number(e.currentTarget.value) * 1000)}
              onPointerUp={(e) => setPace(Number(e.currentTarget.value) * 1000)}
              onKeyUp={(e) => setPace(Number(e.currentTarget.value) * 1000)}
            />
            Loose
          </span>
          <span className="pace-val">{(shownPace / 1e6).toFixed(shownPace % 100_000 === 0 ? 1 : 2)} s</span>
        </div>
      </div>

      <div className="dir-block">
        <div className="mut insp-sec">What the AI did</div>
        {all.length === 0 ? (
          <div className="insp-last">{ran ? "Nothing yet. Pick a style or say what you want, then edit again." : "Nothing yet. Edit with AI to see every decision here."}</div>
        ) : (
          <>
            <div className="dir-filter">
              <span className="seg seg-4" role="radiogroup" aria-label="Show">
                {(
                  [
                    ["zooms", `Zooms ${summary.zooms}`],
                    ["cuts", `Cuts ${summary.cuts}`],
                    ["all", "All"],
                  ] as const
                ).map(([id, text]) => (
                  <button key={id} type="button" role="radio" aria-checked={filter === id} className={filter === id ? "on" : ""} onClick={() => setFilter(id)}>
                    {text}
                  </button>
                ))}
              </span>
            </div>
            <div className="dir-list">
              {rows.slice(0, LIST_MAX).map((d) => (
                <Row key={d.id} d={d} />
              ))}
            </div>
            {rows.length > LIST_MAX && <div className="insp-last">Showing the first {LIST_MAX} of {rows.length}. The timeline has the rest.</div>}
            {rows.length === 0 && <div className="insp-last">No {filter === "zooms" ? "zooms" : "cuts"} from the AI.</div>}
          </>
        )}
        <div className="insp-last">
          {count(summary.zooms, "zoom")}, {count(summary.cuts, "cut")} by the AI.
          {summary.removed > 0 && (
            <>
              {" "}
              {summary.removed} removed by you.{" "}
              <button type="button" className="ce-link" onClick={restoreRemoved}>
                Bring back
              </button>
            </>
          )}
        </div>
      </div>
      <div className="dir-block">
        <div className="mut insp-sec">Include</div>
        {(
          [
            ["silences", "Silences"],
            ["fillers", "Ums"],
            ["mistakes", "Mistakes"],
            ["zooms", "AI zooms"],
            ["captions", "Captions"],
          ] as const
        ).map(([k, label]) => (
          <div key={k} className="k34-wrap">
            <Toggle label={label} on={ai.kinds[k]} onChange={(on) => setKind(k, on)} compact />
          </div>
        ))}
      </div>

    </div>
  );
}
