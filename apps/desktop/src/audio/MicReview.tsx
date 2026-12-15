import { useEffect, useRef, useState } from "react";
import type { Project } from "@marz/format";
import { Icon } from "../components/Icon";
import { mmss } from "../components/timecode";
import { isTauri } from "../platform";
import { useAppStore } from "../state/appStore";
import { useEditorStore } from "../state/editorStore";
import { cleanOpts, ensureCleanMic } from "./cleanMic";

function stamp(us: number) {
  const ms = Math.floor(us / 1000);
  return mmss(ms * 1000) + "." + String(ms % 1000).padStart(3, "0");
}

/** Audition the source track around the playhead, even inside a cut. Both buttons replay
 * the same interval and bypass mix settings. No audition changes the project or export. */
export function MicReview({ project }: { project: Project }) {
  const storage = useEditorStore(s => s.storage);
  const report = useEditorStore(s => s.micReport);
  const dir = useAppStore(s => s.dir);
  const player = useRef<HTMLAudioElement | null>(null);
  const request = useRef(0);
  const [active, setActive] = useState(false);
  const [status, setStatus] = useState("");
  const [selected, setSelected] = useState("");
  const mic = project.tracks.mic;
  function release() {
    request.current++;
    const el = player.current;
    player.current = null;
    if (el) {
      el.onloadedmetadata = el.ontimeupdate = el.onended = el.onerror = null;
      el.pause();
      el.removeAttribute("src");
      el.load();
    }
  }
  function stop(message = "") {
    release();
    setActive(false);
    setStatus(message);
  }
  useEffect(() => {
    setSelected("");
    setStatus("");
    setActive(false);
    const unsub = useEditorStore.subscribe((s, prev) => {
      if (s.seekRequest !== prev.seekRequest) setSelected("");
      if ((s.playing && !prev.playing) || s.seekRequest !== prev.seekRequest) stop();
    });
    return () => { unsub(); release(); };
  }, [storage]);
  async function listen(cleaned: boolean) {
    if (!mic || !storage || !dir) return;
    const editor = useEditorStore.getState();
    editor.pause();
    stop();
    const id = request.current;
    const t = editor.playheadUs;
    const start = Math.max(0, t - 1_500_000, mic.offsetUs);
    const end = Math.min(project.durationUs, t + 1_500_000);
    if (end <= start) { setStatus("The audio track starts after this point."); return; }
    setActive(true);
    setStatus(cleaned ? "Preparing cleaned audio..." : "Opening original audio...");
    try {
      const file = cleaned ? await ensureCleanMic(dir, mic.file, cleanOpts(editor.project!, editor.words)) : mic.file;
      if (request.current !== id) return;
      if (!file) { stop("Could not prepare cleaned audio."); return; }
      const el = new Audio();
      player.current = el;
      const failed = () => { if (request.current === id) stop("Could not play this audio sample."); };
      el.onerror = failed;
      el.onloadedmetadata = () => {
        const from = (start - mic.offsetUs) / 1e6;
        if (from >= el.duration) { stop("The audio track ends before this point."); return; }
        el.currentTime = from;
        setStatus((cleaned ? "Cleaned" : "Original") + " from " + stamp(start));
        void el.play().catch(failed);
      };
      el.ontimeupdate = () => {
        if (el.currentTime >= (end - mic.offsetUs) / 1e6) stop();
      };
      el.onended = () => stop();
      el.src = storage.fileUrl(file);
    } catch { if (request.current === id) stop("Could not open this audio sample."); }
  }
  return <section aria-label="Review audio">
    {report && <>
      <div className="insp-last">{report.gaps.length ? "Capture padding intervals: " + report.gaps.length + "." : "No capture padding logged."}
        {report.lost && " Microphone disconnected."}{report.partial && " Some parts have no capture report."}</div>
      {report.gaps.length > 0 && <label className="mic-gap-picker">Jump to interval
        <select value={selected} onChange={e => {
          const value = e.target.value;
          const gap = report.gaps[Number(value)];
          if (gap) {
            const state = useEditorStore.getState();
            state.pause();
            state.seek(gap.startUs);
            setSelected(value);
          }
        }}>
          <option value="" disabled>Choose a time</option>
          {report.gaps.map((gap, i) => <option key={i} value={i}>
            {stamp(gap.startUs)} · {((gap.endUs - gap.startUs) / 1000).toFixed(1)} ms · {gap.kind === "tail" ? "End padding" : "Capture gap"}
          </option>)}
        </select>
      </label>}
    </>}
    <div className="insp-last">Listen around the playhead. Only this track plays.</div>
    <div className="btns">
      <button type="button" className="fb fb-line" onClick={() => void listen(false)}><Icon name="play" size={14} />Listen to original</button>
      {isTauri() && <button type="button" className="fb fb-line" onClick={() => void listen(true)}><Icon name="play" size={14} />Listen to cleaned</button>}
      {active && <button type="button" className="fb fb-line" onClick={() => stop()}><Icon name="stop" size={14} />Stop sample</button>}
    </div>
    <div aria-live="polite" className="insp-last">{status}</div>
  </section>;
}
