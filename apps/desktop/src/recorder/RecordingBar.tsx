// The bar while recording: rec square and timer, Pause, Mute mic with meter, one button per zoom
// preset, Zoom out, Draw, Hide cursor, Hide all, Stop. With Hide all on, the bar is one small dot. DESIGN-SYSTEM.md section 6 "Recorder: bar WHILE recording", mockup
// Recorder-Recording.dc.html. Every button calls the same Rust function as its global hotkey.
import { useEffect, useLayoutEffect, useRef, useState, type PointerEvent as ReactPointerEvent } from "react";
import { Icon } from "../components/Icon";
import { hotkeyNow, useHotkeys } from "../settings/hotkeyStore";
import { pausedForLine } from "./allDay";
import { nextReminder, reminderText } from "./reminder";
import { recorderApi, type DotSide } from "./recorderApi";
import { useRecLive } from "./recLive";
import { sessionPresetId, useRecorder } from "./recorderStore";
import { meterLit, METER_BARS } from "./regionMath";
import { SetupBar } from "./SetupBar";
import { formatTimer } from "./timer";

const BAR_HEIGHTS = [8, 11, 14, 17];
/** The bar's top edge while recording, at 1440 x 900. */
const BAR_TOP = 716;
/** Room kept free on each side of the bar on the monitor. */
const BAR_GUTTER = 16;

/** The bar window's content: the setup until Rust reports Recording, then the recording bar. */
export function Bar({ placed = false }: { placed?: boolean }) {
  const recording = useRecLive((l) => l.rec.recording);
  const hidden = useRecLive((l) => l.rec.uiHidden);
  if (!recording) return <SetupBar placed={placed} />;
  return hidden ? <Dot placed={placed} /> : <RecordingBar placed={placed} />;
}

/** The Hide all dot's size and its default place: in from the monitor's bottom-right corner, above the taskbar. */
const DOT = 32;
const DOT_RIGHT = 16;
const DOT_BOTTOM = 64;
/** A press that moves less than this is a click (show all), not a drag. */
const CLICK_PX = 4;

/** Hide all: the bar as one small square (DESIGN-SYSTEM.md "Recorder: Hide all dot"). A click brings
 * everything back, a drag moves it. The window is the dot's size, so nothing else takes clicks. */
export function Dot({ placed = false }: { placed?: boolean }) {
  const api = recorderApi();
  const paused = useRecLive((l) => l.rec.paused);
  const muted = useRecLive((l) => l.rec.muted);
  const warning = useRecLive((l) => l.warning);
  const key = useHotkeys((k) => k.bindings.hideAll);
  const [tip, setTip] = useState(false);
  // Pause and mute are easy to forget behind a 32 px dot: every ten minutes it says so out loud.
  const [reminder, setReminder] = useState<string | null>(null);
  const held = useRef<{ since: number | null; last: number | null }>({ since: null, last: null });
  useEffect(() => {
    // `since` keeps its first value while something stays held back; it resets when nothing is.
    held.current = reminderText(paused, muted) ? { since: held.current.since ?? Date.now(), last: held.current.last } : { since: null, last: null };
    if (!reminderText(paused, muted)) setReminder(null);
    const id = window.setInterval(() => {
      const text = reminderText(paused, muted);
      const at = Date.now();
      if (text && nextReminder({ since: held.current.since, lastReminder: held.current.last, now: at })) {
        held.current.last = at;
        setReminder(text);
        window.setTimeout(() => setReminder(null), 8000);
      }
    }, 15_000);
    return () => window.clearInterval(id);
  }, [paused, muted]);
  const [side, setSide] = useState<DotSide>({ right: true, bottom: true });
  const wrapRef = useRef<HTMLDivElement>(null);
  const press = useRef<{ x: number; y: number } | null>(null);

  useLayoutEffect(() => {
    const wrap = wrapRef.current;
    if (!wrap) return;
    const fit = () => {
      void api.fitDot(wrap.offsetWidth, wrap.offsetHeight, DOT, DOT_RIGHT, DOT_BOTTOM).then(
        (s) => setSide((o) => (o.right === s.right && o.bottom === s.bottom ? o : s)),
        () => undefined,
      );
    };
    fit();
    const ro = new ResizeObserver(fit);
    ro.observe(wrap, { box: "border-box" });
    return () => ro.disconnect();
  }, [api]);

  const showAll = () => void api.hideAll(false).catch(() => undefined);
  const down = (e: ReactPointerEvent<HTMLButtonElement>) => {
    if (e.button !== 0) return;
    press.current = { x: e.screenX, y: e.screenY };
    setTip(false);
    e.currentTarget.setPointerCapture(e.pointerId);
  };
  const move = (e: ReactPointerEvent<HTMLButtonElement>) => {
    const p = press.current;
    if (!p || (Math.abs(e.screenX - p.x) < CLICK_PX && Math.abs(e.screenY - p.y) < CLICK_PX)) return;
    press.current = null;
    if (e.currentTarget.hasPointerCapture(e.pointerId)) e.currentTarget.releasePointerCapture(e.pointerId);
    api.dragBar();
  };
  const up = () => {
    if (!press.current) return;
    press.current = null;
    showAll();
  };

  const heldText = reminderText(paused, muted);
  const text = warning ?? reminder ?? `${heldText ? `${heldText} ` : ""}Show all / ${key}`;
  const shout = warning ?? reminder;
  const tipEl = (tip || !!reminder) && <span className="rd-tip">{text}</span>;
  return (
    <div
      ref={wrapRef}
      className={`rd-wrap${side.right ? " right" : ""}${side.bottom ? " bottom" : ""}${placed ? " placed" : ""}`}
      style={placed ? (side.bottom ? { right: DOT_RIGHT, bottom: DOT_BOTTOM } : { left: DOT_RIGHT, top: DOT_RIGHT }) : undefined}
    >
      {side.bottom && tipEl}
      <button
        type="button"
        className={`rd-dot${shout ? " warn" : ""}`}
        aria-label={shout ? `Show all. ${shout}` : "Show all"}
        onPointerEnter={() => setTip(true)}
        onPointerLeave={() => setTip(false)}
        onFocus={() => setTip(true)}
        onBlur={() => setTip(false)}
        onPointerDown={down}
        onPointerMove={move}
        onPointerUp={up}
        onPointerCancel={() => (press.current = null)}
        // Keyboard only (a mouse click is handled on pointer up, so a drag is not a click).
        onClick={(e) => e.detail === 0 && showAll()}
      >
        {warning ? <Icon name="alert" size={14} /> : paused ? <Icon name="pause" size={14} /> : muted ? <Icon name="micoff" size={14} /> : <i />}
      </button>
      {!side.bottom && tipEl}
    </div>
  );
}

/** The design's tooltip over a bar button ("Zoom to Cart total / Ctrl+1"), shown on hover or focus. */
function Tip({ id, text, tip }: { id: string; text: string; tip: string | null }) {
  return tip === id ? <span className="rr-tip">{text}</span> : null;
}

export function RecordingBar({ placed = false }: { placed?: boolean }) {
  const api = recorderApi();
  const rec = useRecLive((l) => l.rec);
  const warning = useRecLive((l) => l.warning);
  const presets = useRecorder((s) => s.presets);
  const keys = useHotkeys((k) => k.bindings);
  const [level, setLevel] = useState(0);
  const [tip, setTip] = useState<string | null>(null);
  // While the pointer is over the bar window, the window grows 28px upward so a tooltip fits above
  // the bar. The page is anchored to the window's bottom and Rust keeps the bar's top in place, so
  // nothing moves under the pointer. Not while it is out: that strip would take clicks.
  const [room, setRoom] = useState(false);
  const [stopping, setStopping] = useState(false);
  const wrapRef = useRef<HTMLDivElement>(null);
  const barRef = useRef<HTMLDivElement>(null);
  const [top, setTop] = useState(0);
  // Wider than the monitor (many presets, long names, a 1280 screen): step 1, Draw and Hide cursor
  // show their icons only; step 2 (still too wide), the zoom buttons show their numbers only and
  // Zoom out its icon. The labels move into the tooltips; Hide all always keeps its label. Latched
  // for the recording (nothing on the bar changes width afterwards), so it cannot flip back and forth.
  const [squeeze, setSqueeze] = useState(0);
  const compact = squeeze >= 1;
  const tight = squeeze >= 2;
  // The step on screen when the bar is measured (a measure steps one past what it saw, never twice).
  const shown = useRef(0);
  shown.current = squeeze;

  useEffect(() => api.onLevel(setLevel), [api]);

  // Esc does nothing while recording (Stop or Ctrl+Shift+R ends it).
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") e.preventDefault();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  // Size the window around the content, the bar's top edge at the recording position.
  useLayoutEffect(() => {
    const wrap = wrapRef.current;
    const bar = barRef.current;
    if (!wrap || !bar) return;
    const fit = () => {
      setTop(bar.offsetTop);
      const room = (api.fake ? window.innerWidth : api.monitor.width / window.devicePixelRatio) - 2 * BAR_GUTTER;
      if (bar.offsetWidth > room) setSqueeze((n) => Math.max(n, Math.min(2, shown.current + 1)));
      if (!placed) void api.fitBar(wrap.offsetWidth, wrap.offsetHeight, bar.offsetTop, true).catch(() => undefined);
    };
    fit();
    const ro = new ResizeObserver(fit);
    ro.observe(wrap, { box: "border-box" }); // the tooltip room is padding: watch the border box
    return () => ro.disconnect();
  }, [api, placed]);

  const hover = (id: string) => ({
    onPointerEnter: () => setTip(id),
    onPointerLeave: () => setTip((t) => (t === id ? null : t)),
    onFocus: () => setTip(id),
    onBlur: () => setTip((t) => (t === id ? null : t)),
  });
  const tipProps = { tip };
  const lit = rec.mic && !rec.muted ? meterLit(level) : 0;
  const stop = () => {
    if (stopping) return;
    setStopping(true);
    api.stop().catch(() => setStopping(false));
  };

  return (
    <div
      ref={wrapRef}
      className={`rb-wrap rec${room ? " tipping" : ""}${placed ? " placed" : ""}`}
      style={placed ? { top: BAR_TOP - top } : undefined}
      onPointerEnter={placed ? undefined : () => setRoom(true)}
      onPointerLeave={placed ? undefined : () => setRoom(false)}
    >
      <div className="rb-stack">
        {rec.pausedFor && (
          <div className="rb-err rb-note" role="status">
            {pausedForLine(rec.pausedFor)}
          </div>
        )}
        {warning && (
          <div className="rb-err" role="status">
            <Icon name="alert" size={13} />
            {warning}
          </div>
        )}
        {/* A press on the bar's empty parts or the timer drags the bar window. */}
        <div
          ref={barRef}
          className="rb-bar rr-bar"
          onPointerDown={(e) => e.button === 0 && (e.target as HTMLElement).closest("button, select, label") === null && api.dragBar()}
        >
          <span className="rr-time" role="timer" aria-label="Recording time">
            <i className="rr-sq" />
            <b>{formatTimer(rec.recUs)}</b>
          </span>
          <button
            type="button"
            className={`rr-b${rec.paused ? " on" : ""}`}
            onClick={() => void (rec.paused ? api.resume() : api.pause()).catch(() => undefined)}
            {...hover("pause")}
          >
            <Icon name={rec.paused ? "play" : "pause"} size={16} />
            {/* Both words in one cell, so the button keeps its width and nothing moves. */}
            <span className="rr-swap">
              <span className={rec.paused ? "off" : undefined}>Pause</span>
              <span className={rec.paused ? undefined : "off"}>Resume</span>
            </span>
            <Tip id="pause" text={`${rec.paused ? "Resume" : "Pause"}${rec.allDay ? "" : ` / ${keys.pause}`}`} {...tipProps} />
          </button>
          <button
            type="button"
            className={`rr-b${rec.muted ? " on" : ""}`}
            aria-label={rec.muted ? "Unmute mic" : "Mute mic"}
            aria-pressed={rec.muted}
            disabled={!rec.mic}
            onClick={() => void api.setMuted(!rec.muted).catch(() => undefined)}
            {...hover("mute")}
          >
            <Icon name={rec.muted ? "micoff" : "mic"} size={16} />
            {/* Both words in one cell, so the button keeps its width and nothing moves. */}
            <span className="rr-swap">
              <span className={rec.muted ? "off" : undefined}>Mute</span>
              <span className={rec.muted ? undefined : "off"}>Unmute</span>
            </span>
            {/* Unlit while muted or without a mic. */}
            <span className="rb-meter" aria-hidden="true">
              {Array.from({ length: METER_BARS }, (_, i) => (
                <i key={i} className={i < lit ? "lit" : undefined} style={{ height: BAR_HEIGHTS[i % 4] }} />
              ))}
            </span>
            <Tip id="mute" text={rec.mic ? `${rec.muted ? "Unmute mic" : "Mute mic"}${rec.allDay ? "" : ` / ${keys.mute}`}` : "Recording without a mic"} {...tipProps} />
          </button>
          <i className="rb-sep" />
          {presets.map((p) => {
            const id = sessionPresetId(p.id);
            const on = rec.activePreset === id;
            return (
              <button
                key={p.id}
                type="button"
                className={`rr-b${on ? " on" : ""}`}
                aria-pressed={on}
                aria-label={tight ? `Zoom to ${p.name}` : undefined}
                onClick={() => void api.zoom(id).catch(() => undefined)}
                {...hover(id)}
              >
                <Icon name="zoomadd" size={16} />
                <b>{p.id}</b>
                {!tight && p.name}
                <Tip id={id} text={`Zoom to ${p.name} / ${keys[`preset${p.id}` as keyof typeof keys] ?? `Ctrl+${p.id}`}`} {...tipProps} />
              </button>
            );
          })}
          <button
            type="button"
            className="rr-b"
            aria-label={tight ? "Zoom out" : undefined}
            onClick={() => void api.zoom(null).catch(() => undefined)}
            {...hover("out")}
          >
            <Icon name="zoomout" size={16} />
            {!tight && "Zoom out"}
            <Tip id="out" text={`Zoom out / ${keys.zoomOut}`} {...tipProps} />
          </button>
          <i className="rb-sep" />
          {/* Draw mode (DESIGN-SYSTEM.md "Recorder: draw mode"). Not while paused. */}
          <button
            type="button"
            className={`rr-b${rec.drawing ? " on" : ""}`}
            aria-pressed={rec.drawing}
            disabled={rec.paused}
            aria-label={compact ? (rec.drawing ? "Stop drawing" : "Draw on screen") : undefined}
            onClick={() => void api.toggleDraw(!rec.drawing).catch(() => undefined)}
            {...hover("draw")}
          >
            <Icon name="pen" size={16} />
            {!compact && (
              <span className="rr-swap">
                <span className={rec.drawing ? "off" : undefined}>Draw</span>
                <span className={rec.drawing ? undefined : "off"}>Drawing</span>
              </span>
            )}
            <Tip id="draw" text={rec.paused ? "Resume to draw" : rec.drawing ? `Stop drawing / ${keys.draw}` : `Draw on screen / ${keys.draw}`} {...tipProps} />
          </button>
          {/* Live hide cursor: logged for the editor; the real cursor and the capture do not change. */}
          <button
            type="button"
            className={`rr-b tip-end${rec.cursorHidden && !rec.cursorBaked ? " on" : ""}`}
            aria-pressed={rec.cursorHidden && !rec.cursorBaked}
            disabled={rec.cursorBaked}
            aria-label={compact ? (rec.cursorHidden && !rec.cursorBaked ? "Show cursor" : "Hide cursor") : undefined}
            onClick={() => void api.toggleCursor(!rec.cursorHidden).catch(() => undefined)}
            {...hover("cursor")}
          >
            <Icon name="cursor" size={16} />
            {!compact && (
              <span className="rr-swap">
                <span className={rec.cursorHidden && !rec.cursorBaked ? "off" : undefined}>Hide cursor</span>
                <span className={rec.cursorHidden && !rec.cursorBaked ? undefined : "off"}>Show cursor</span>
              </span>
            )}
            <Tip
              id="cursor"
              text={
                rec.cursorBaked
                  ? "Cursor is in the picture. It cannot be hidden."
                  : `${rec.cursorHidden ? "Show" : "Hide"} cursor in the video / ${keys.hideCursor}`
              }
              {...tipProps}
            />
          </button>
          {/* Hide all: every recorder visual off the screen, the bar becomes one dot. Keeps its label on a compact bar. */}
          <button type="button" className="rr-b tip-end" onClick={() => void api.hideAll(true).catch(() => undefined)} {...hover("hideall")}>
            <Icon name="eyeoff" size={16} />
            Hide all
            <Tip id="hideall" text={`Hide everything on screen / ${keys.hideAll}`} {...tipProps} />
          </button>
          <i className="rb-sep" />
          <button type="button" className="rr-stop" disabled={stopping} onClick={stop} {...hover("stop")}>
            <Icon name="stop" size={14} />
            Stop
            <Tip id="stop" text={rec.allDay ? "Stop All day" : `Stop and open in the editor / ${keys.recordStop}`} {...tipProps} />
          </button>
        </div>
      </div>
      <div className="rb-chip">
        <Icon name="eyeoff" size={13} />
        Both bars are never captured in the recording
      </div>
    </div>
  );
}
