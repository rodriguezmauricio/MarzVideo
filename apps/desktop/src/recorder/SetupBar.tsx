// The bar before recording: mic picker and meter, camera picker and toggle, Computer sound, Hide cursor, Record, and the
// "never captured" chip. DESIGN-SYSTEM.md section 6 "Recorder: bar BEFORE recording".
import { KEYS_PRIVACY } from "../settings/rows";
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { ChecklistButton, ChecklistPanel } from "../checklist/ChecklistSetup";
import { Icon } from "../components/Icon";
import { MicTestPanel } from "./MicTestPanel";
import { useMicTest } from "./useMicTest";
import { hotkeyNow, useHotkeys } from "../settings/hotkeyStore";
import { matchesCombo } from "../settings/hotkeyMap";
import { NO_FFMPEG, NO_MIC, recorderApi, type BarInfo } from "./recorderApi";
import { useRecLive } from "./recLive";
import { allDaySizeLine } from "./allDay";
import { currentSetup, recordOptions, useRecorder } from "./recorderStore";
import { captureSize, FPS_CAPPED, fpsCapped, meterLit, METER_BARS } from "./regionMath";

const BAR_HEIGHTS = [8, 11, 14, 17];

const ALL_DAY_TIP =
  "Records the screen at 720p and your voice for hours, in 30 minute parts. Pauses by itself while a bank, password or chat window is in front (Settings, Never record). Files stay on this laptop.";

const START_HIDDEN_TIP =
  "Starts the recording with everything hidden. Only a small square stays in the corner: click it to bring everything back.";

type Phase = "setup" | "starting";

/** `placed`: drawn inside the fake overlay page at its design position (bar top at y 704). */
export function SetupBar({ placed = false }: { placed?: boolean }) {
  const api = recorderApi();
  const s = useRecorder();
  const recordKey = useHotkeys((k) => k.bindings.recordStop);
  const [info, setInfo] = useState<BarInfo | null>(null);
  const [level, setLevel] = useState(0);
  const [phase, setPhase] = useState<Phase>(() => (new URLSearchParams(window.location.search).get("state") === "starting" ? "starting" : "setup"));
  const [regionError, setRegionError] = useState<string | null>(null);
  const [startError, setStartError] = useState<string | null>(null);
  const [cameraError, setCameraError] = useState<string | null>(null);
  // `?fake&checklist=open` opens the panel for the design check.
  const [micTestOpen, setMicTestOpen] = useState(false);
  const micTestChip = useRef<HTMLButtonElement>(null);
  const micTest = useMicTest(api.micTest);
  const [listOpen, setListOpen] = useState(() => new URLSearchParams(window.location.search).get("checklist") === "open");
  const failed = useRecLive((l) => l.failed);
  const warning = useRecLive((l) => l.warning);
  const wrapRef = useRef<HTMLDivElement>(null);
  const barRef = useRef<HTMLDivElement>(null);
  const [top, setTop] = useState(0);

  useEffect(() => {
    api.info().then(setInfo, () => setInfo({ mics: [], cameras: [], ffmpeg: true }));
    const offLevel = api.onLevel(setLevel);
    const offCam = api.onCameraError(setCameraError);
    return () => {
      offLevel();
      offCam();
    };
  }, [api]);

  const mics = info?.mics ?? [];
  const mic = mics.find((m) => m.id === s.micId) ?? mics.find((m) => m.default) ?? mics[0] ?? null;
  const micId = mic?.id ?? null;
  const cameras = info?.cameras ?? [];
  const camera = cameras.find((c) => c.id === s.cameraId) ?? cameras[0] ?? null;
  const cameraOn = s.cameraOn && camera !== null && !s.allDay;

  // The meter follows the picked mic during setup. Each start replaces the running meter in Rust
  // (serialized there), so the cleanup only drops a stale result; it does not send a stop that
  // could overtake the next start. Closing the recorder stops the meter.
  useEffect(() => {
    if (!info || phase !== "setup" || !micId) return;
    let current = true;
    api.startMeter(micId).catch(() => current && setLevel(0));
    return () => {
      current = false;
    };
  }, [api, info, micId, phase]);

  // The engine checks the region (normalize_region); the bar shows its sentence.
  const regionKey = s.mode === "full" ? "full" : `${s.region.x},${s.region.y},${s.region.w},${s.region.h}`;
  useEffect(() => {
    if (s.mode === "full") return setRegionError(null);
    let live = true;
    void api.checkRegion(s.region).then((e) => live && setRegionError(e));
    return () => {
      live = false;
    };
  }, [api, regionKey]);

  const error =
    info && !info.ffmpeg
      ? NO_FFMPEG
      : (regionError ?? startError ?? failed ?? (info && mics.length === 0 ? NO_MIC : null) ?? (cameraOn ? cameraError : null) ?? warning);
  const blocked = !info || !info.ffmpeg || regionError !== null;
  // A fact, not an error: above 2560 x 1440 the engine records at 30 fps. An error takes its place.
  const size = captureSize(s.mode, s.region, api.monitor);
  // "All day" records at 10 fps, so the 30 fps cap never applies there.
  const note = !error && !s.allDay && fpsCapped(size.width, size.height) ? `${FPS_CAPPED}.` : null;

  const dismissMicTest = (restoreFocus = false) => {
    setMicTestOpen(false);
    void micTest.cancel();
    if (restoreFocus) micTestChip.current?.focus();
  };
  const toggleMicTest = () => {
    if (!micId || phase !== "setup") return;
    if (micTestOpen) dismissMicTest(true);
    else {
      setListOpen(false);
      setMicTestOpen(true);
    }
  };

  const record = async () => {
    if (phase !== "setup" || blocked || micTest.busy) return;
    if (micTestOpen) dismissMicTest();
    setPhase("starting");
    setListOpen(false);
    setStartError(null);
    useRecLive.getState().clearMessages();
    const setup = { ...currentSetup(), micId, cameraId: camera?.id ?? null, cameraOn };
    try {
      // The overlay's preview holds the camera: let it go so the engine can open it.
      if (cameraOn) await api.cameraPreview(false);
      // Resolves after Rust reported Recording; the bar window then shows the recording bar.
      await api.record(recordOptions(setup, api.monitor));
    } catch (err) {
      setStartError(typeof err === "string" ? err : String(err));
      setPhase("setup");
      if (cameraOn) void api.cameraPreview(true);
    }
  };
  const recordRef = useRef(record);
  recordRef.current = record;
  const micTestKeys = useRef({ open: micTestOpen, close: dismissMicTest, toggle: toggleMicTest });
  micTestKeys.current = { open: micTestOpen, close: dismissMicTest, toggle: toggleMicTest };

  useEffect(() => api.onRecordRequest(() => void recordRef.current()), [api]);
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.preventDefault();
        if (micTestKeys.current.open) micTestKeys.current.close(true);
        else void api.close();
      } else if (matchesCombo(e, hotkeyNow("recordStop"))) {
        e.preventDefault();
        void recordRef.current();
      } else if (e.code === "KeyM" && !e.repeat && !e.altKey && !e.ctrlKey && !e.metaKey && !e.shiftKey) {
        const target = e.target as HTMLElement | null;
        if (!target?.closest("input,textarea,select,[contenteditable=true]")) {
          e.preventDefault();
          micTestKeys.current.toggle();
        }
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [api]);

  // Size the window around the content, the bar's top edge at the design position.
  useLayoutEffect(() => {
    const wrap = wrapRef.current;
    const bar = barRef.current;
    if (!wrap || !bar) return;
    const fit = () => {
      setTop(bar.offsetTop);
      if (!placed) void api.fitBar(wrap.offsetWidth, wrap.offsetHeight, bar.offsetTop, false).catch(() => undefined);
    };
    fit();
    const ro = new ResizeObserver(fit);
    ro.observe(wrap);
    return () => ro.disconnect();
  }, [api, placed]);

  const lit = mics.length ? meterLit(level) : 0;
  const availableWidth = (api.fake ? window.innerWidth : api.monitor.width / window.devicePixelRatio) - 32;

  return (
    <div ref={wrapRef} className={`rb-wrap${placed ? " placed" : ""}`} style={placed ? { top: 704 - top } : undefined}>
      <div className="rb-stack rb-setup-stack" style={{ maxWidth: availableWidth }}>
        {error && (
          <div className="rb-err" role="status">
            <Icon name="alert" size={13} />
            {error}
          </div>
        )}
        {note && (
          <div className="rb-err rb-note" role="status">
            {note}
          </div>
        )}
        {listOpen && phase === "setup" && !s.allDay && <ChecklistPanel close={() => setListOpen(false)} />}
        {micTestOpen && phase === "setup" && (
          <MicTestPanel key={micId} micName={mic?.name ?? null} status={micTest.status}
            onStart={() => { if (micId) void micTest.start(micId); }}
            onCancel={() => void micTest.cancel()}
            onClose={() => dismissMicTest(true)} />
        )}
        {/* A press on the bar's empty parts drags the bar window. */}
        <div ref={barRef} className="rb-bar" onPointerDown={(e) => e.button === 0 && e.target === e.currentTarget && api.dragBar()}>
          <div className="rb-mic">
            <Icon name="mic" size={16} />
            <label className="rb-pick">
              <span className="rb-name">{mic ? mic.name : "No microphone"}</span>
              <Icon name="down" size={12} />
              <select
                aria-label="Microphone"
                value={micId ?? ""}
                disabled={!mics.length || phase !== "setup" || micTest.busy}
                onChange={(e) => {
                  void micTest.cancel();
                  s.update({ micId: e.target.value });
                }}
              >
                {mics.map((m) => (
                  <option key={m.id} value={m.id}>
                    {m.name}
                  </option>
                ))}
              </select>
            </label>
            <span className="rb-meter" aria-hidden="true">
              {Array.from({ length: METER_BARS }, (_, i) => (
                <i key={i} className={i < lit ? "lit" : undefined} style={{ height: BAR_HEIGHTS[i % 4] }} />
              ))}
            </span>
          </div>
          <i className="rb-sep" />
          <div className="rb-mic rb-cam">
            <Icon name="camera" size={16} />
            <label className="rb-pick">
              <span className="rb-name">{camera ? camera.name : "No camera"}</span>
              <Icon name="down" size={12} />
              <select
                aria-label="Camera"
                value={camera?.id ?? ""}
                disabled={!cameras.length || phase !== "setup"}
                onChange={(e) => s.update({ cameraId: e.target.value })}
              >
                {cameras.map((c) => (
                  <option key={c.id} value={c.id}>
                    {c.name}
                  </option>
                ))}
              </select>
            </label>
            <button
              type="button"
              className="rb-toggle"
              role="switch"
              aria-label="Record the camera"
              aria-checked={cameraOn}
              disabled={!camera || phase !== "setup" || s.allDay}
              onClick={() => s.update({ cameraOn: !s.cameraOn, cameraId: camera?.id ?? null })}
            >
              <i className={`rtg${!camera ? " off" : cameraOn ? " on" : ""}`}>{camera && <i />}</i>
            </button>
          </div>
          <i className="rb-sep" />
          <button
            type="button"
            className="rb-cursor"
            role="switch"
            aria-checked={s.systemAudio && !s.allDay}
            disabled={phase !== "setup" || s.allDay}
            onClick={() => s.update({ systemAudio: !s.systemAudio })}
          >
            <Icon name="speaker" size={16} />
            Computer sound
            <i className={`rtg${s.systemAudio && !s.allDay ? " on" : ""}`}>
              <i />
            </i>
          </button>
          <button
            type="button"
            className="rb-cursor"
            role="switch"
            aria-checked={s.cursorHidden}
            disabled={phase !== "setup"}
            onClick={() => s.update({ cursorHidden: !s.cursorHidden })}
          >
            <Icon name="cursor" size={16} />
            Hide cursor
            <i className={`rtg${s.cursorHidden ? " on" : ""}`}>
              <i />
            </i>
          </button>
          <ChecklistButton open={listOpen && phase === "setup" && !s.allDay} toggle={() => { if (micTestOpen) dismissMicTest(); setListOpen(!listOpen); }} disabled={phase !== "setup" || s.allDay} />
          <button type="button" className={`rb-rec${phase === "starting" ? " starting" : ""}`} disabled={phase !== "setup" || blocked || micTest.busy} onClick={() => void record()}>
            <Icon name="dot" size={16} />
            {phase === "starting" ? "Starting..." : "Record"}
            <span className="hk">{recordKey}</span>
          </button>
        </div>
      </div>
      {/* Never wider than the monitor: on a 1280 screen with All day on, the size line wraps under. */}
      <div className="rb-chips" style={{ maxWidth: availableWidth }}>
        <button ref={micTestChip} type="button" className="rb-chip rb-test-chip" aria-expanded={micTestOpen}
          aria-controls={micTestOpen ? "mic-test-panel" : undefined} aria-keyshortcuts="M"
          disabled={!micId || phase !== "setup"} title="Test mic / M" onClick={toggleMicTest}>
          <Icon name="mic" size={13} />
          Test mic
          <span className="hk">M</span>
        </button>
        <div className="rb-chip">
          <Icon name="eyeoff" size={13} />
          Both bars are never captured in the recording
        </div>
        {/* Log shortcuts sits on the chip line: the bar itself is full at 1440 wide. */}
        <button
          type="button"
          className="rb-chip rb-keys"
          role="switch"
          aria-checked={s.logKeys && !s.allDay}
          disabled={phase !== "setup" || s.allDay}
          data-tip={KEYS_PRIVACY}
          onClick={() => s.update({ logKeys: !s.logKeys })}
        >
          <Icon name="keys" size={13} />
          Log shortcuts
          <i className={`rtg${s.logKeys && !s.allDay ? " on" : ""}`}>
            <i />
          </i>
        </button>
        {/* All day: a life log of screen and voice. Chip line too: the bar is full at 1440 wide. */}
        <button
          type="button"
          className="rb-chip rb-keys"
          role="switch"
          aria-checked={s.allDay}
          disabled={phase !== "setup"}
          data-tip={ALL_DAY_TIP}
          onClick={() => s.update({ allDay: !s.allDay })}
        >
          <Icon name="clock" size={13} />
          All day
          <i className={`rtg${s.allDay ? " on" : ""}`}>
            <i />
          </i>
        </button>
        {/* Start hidden: the recording starts with Hide all on (only the dot shows). Screen only. */}
        <button
          type="button"
          className="rb-chip rb-keys"
          role="switch"
          aria-checked={s.startHidden}
          disabled={phase !== "setup"}
          data-tip={START_HIDDEN_TIP}
          onClick={() => s.update({ startHidden: !s.startHidden })}
        >
          <Icon name="eyeoff" size={13} />
          Start hidden
          <i className={`rtg${s.startHidden ? " on" : ""}`}>
            <i />
          </i>
        </button>
        {s.allDay && (
          <div className="rb-chip rb-size" role="status">
            {allDaySizeLine(size.width, size.height, mics.length > 0)}
          </div>
        )}
      </div>
    </div>
  );
}
