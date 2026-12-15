import { useMemo, useState } from "react";
import { isEditIncluded, type Project } from "@marz/format";
import { setAiEditIncluded } from "@marz/timeline";
import { useEditorStore } from "../state/editorStore";
import { Icon } from "../components/Icon";
import { mmsst, seconds1 } from "../components/timecode";
import { cutCapLabel } from "../components/zoomLabels";
import { aiCutsInOrder, startIndex } from "./reviewOrder";

/** What a cut without its own reason says, by kind. */
const FALLBACK_WHY: Record<string, string> = {
  silence: "Nobody talks here.",
  filler: "A filler word, like um.",
  mistake: "A slip that is said again right after.",
};

/** Seconds of lead-in before a cut when he plays it, so he hears what comes before. */
const LEAD_US = 2_000_000;

/**
 * Review queue (Studio direction A with the queue from C): one AI cut at a time, with its reason,
 * a Play that starts a little before it, and Keep or Cut. Keep only switches the cut off, so it
 * can always be switched back; nothing is deleted.
 */
export function ReviewQueue({ project }: { project: Project }) {
  const cuts = useMemo(() => aiCutsInOrder(project), [project]);
  const apply = useEditorStore((s) => s.apply);
  const [at, setAt] = useState(() => startIndex(cuts, useEditorStore.getState().playheadUs));
  if (cuts.length === 0) return null;
  const i = Math.min(at, cuts.length - 1);
  const cut = cuts[i]!;
  const cutOn = isEditIncluded(cut);
  const nKept = cuts.filter((c) => !isEditIncluded(c)).length;
  const removedUs = cuts.filter(isEditIncluded).reduce((s, c) => s + (c.endUs - c.startUs), 0);

  const go = (n: number) => {
    const next = Math.max(0, Math.min(cuts.length - 1, n));
    setAt(next);
    const c = cuts[next]!;
    const st = useEditorStore.getState();
    st.pause();
    st.seek(c.startUs);
    st.select({ kind: "cut", id: c.id });
  };
  const decide = (include: boolean) => {
    apply(setAiEditIncluded("cut", cut.id, include));
    if (i < cuts.length - 1) go(i + 1);
  };
  const play = () => {
    const st = useEditorStore.getState();
    st.select({ kind: "cut", id: cut.id });
    st.seek(Math.max(0, cut.startUs - LEAD_US));
    st.play();
  };

  return (
    <div className="rq" aria-label="Review AI cuts">
      <div className="rq-head">
        <span className="rq-count">
          Cut {i + 1} of {cuts.length}
        </span>
        <span className="rq-sum">
          {seconds1(removedUs)} removed{nKept > 0 ? `, ${nKept} kept` : ""}
        </span>
      </div>
      <div className={`rq-card${cutOn ? "" : " rq-kept"}`}>
        <div className="rq-what">
          <b>{cutCapLabel(cut)}</b>
          <span className="rq-time">
            {mmsst(cut.startUs)} / {seconds1(cut.endUs - cut.startUs)}
          </span>
        </div>
        <p className="rq-why">{cut.why ?? FALLBACK_WHY[cut.reason ?? ""] ?? "Cut by the AI."}</p>
        <button type="button" className="rq-play" onClick={play} data-tip="Play from 2 s before the cut">
          <Icon name="play" size={14} />
          Play around it
        </button>
      </div>
      <div className="rq-decide">
        <button type="button" className={`rq-btn${cutOn ? "" : " on"}`} aria-pressed={!cutOn} onClick={() => decide(false)}>
          Keep this part
        </button>
        <button type="button" className={`rq-btn rq-cut${cutOn ? " on" : ""}`} aria-pressed={cutOn} onClick={() => decide(true)}>
          <Icon name="cut" size={14} />
          Cut it
        </button>
      </div>
      <div className="rq-nav">
        <button type="button" className="rq-step" disabled={i === 0} onClick={() => go(i - 1)} aria-label="Previous cut">
          <Icon name="back" size={14} />
          Previous
        </button>
        <button type="button" className="rq-step" disabled={i === cuts.length - 1} onClick={() => go(i + 1)} aria-label="Next cut">
          Next
          <Icon name="back" size={14} turn={180} />
        </button>
      </div>
    </div>
  );
}
