import { useEffect, useRef, useState } from "react";
import { Icon } from "../components/Icon";
import { gapPreroll, MIC_TEST_MS, micTestFlags, micTestTime, type MicTestResult } from "./micTest";
import type { MicTestStatus } from "./useMicTest";

function Countdown({ startedAt }: { startedAt: number }) {
  const [left, setLeft] = useState(MIC_TEST_MS);
  useEffect(() => {
    const update = () => setLeft(Math.max(0, MIC_TEST_MS - (Date.now() - startedAt)));
    update();
    const timer = window.setInterval(update, 100);
    return () => window.clearInterval(timer);
  }, [startedAt]);
  const s = Math.ceil(left / 1_000);
  return (
    <div className="mt-countdown">
      <span>{s > 0 ? "Recording microphone" : "Preparing playback"}</span>
      <progress aria-label="Microphone test progress" value={MIC_TEST_MS - left} max={MIC_TEST_MS} />
      {s > 0 && <span aria-hidden="true">{s} s</span>}
    </div>
  );
}

const level = (value: number | null): string => value === null ? "No signal" : value.toFixed(1) + " dBFS";

function TestResult({ sample }: { sample: MicTestResult }) {
  const audio = useRef<HTMLAudioElement>(null);
  const [loaded, setLoaded] = useState(false);
  const [playing, setPlaying] = useState(false);
  const [time, setTime] = useState(0);
  const [error, setError] = useState(false);
  const duration = sample.durationUs / 1_000_000;
  const flags = micTestFlags(sample);
  const gapCount = sample.gaps.filter(g => g.kind === "gap").length;
  const seek = (seconds: number) => {
    if (!audio.current || !loaded) return;
    audio.current.currentTime = Math.max(0, Math.min(duration, seconds));
    setTime(audio.current.currentTime);
  };
  const play = () => { void audio.current?.play().catch(() => setError(true)); };
  const toggle = () => {
    if (!audio.current) return;
    if (playing) return audio.current.pause();
    if (audio.current.ended) seek(0);
    play();
  };
  return (
    <>
      <div className="mt-player">
        <button type="button" className="mt-button" onClick={toggle} disabled={!loaded || error}
          aria-label={playing ? "Pause mic sample" : "Play mic sample"}>
          <Icon name={playing ? "pause" : "play"} size={14} />{playing ? "Pause" : "Play"}
        </button>
        <input type="range" min={0} max={duration} step={0.01} value={Math.min(duration, time)}
          aria-label="Microphone sample position" aria-valuetext={micTestTime(time * 1_000_000)} disabled={!loaded || error}
          onChange={(e) => seek(Number(e.currentTarget.value))} />
        <span className="faint">{micTestTime(time * 1_000_000)} / {micTestTime(sample.durationUs)}</span>
        <audio ref={audio} preload="auto" src={"data:audio/wav;base64," + sample.wavBase64} onLoadedMetadata={() => setLoaded(true)}
          onPlay={() => setPlaying(true)} onPause={() => setPlaying(false)} onEnded={() => setPlaying(false)}
          onTimeUpdate={(e) => setTime(e.currentTarget.currentTime)} onError={() => setError(true)} />
      </div>
      {error && <div role="alert">Could not play the microphone sample.</div>}
      <div className="mt-levels" role="status">
        <span>Peak <b>{level(sample.peakDbfs)}</b></span>
        <span>Average <b>{level(sample.rmsDbfs)}</b></span>
        {flags.map((flag) => <span className="mt-flag" key={flag}><Icon name="alert" size={12} />{flag}</span>)}
      </div>
      {gapCount === 0 && <p className="faint">No capture gaps detected in this sample.</p>}
      {sample.gaps.length > 0 && (
        <>
          <div className="mt-gaps-head">{gapCount > 0 && `${gapCount} capture ${gapCount === 1 ? "gap" : "gaps"}. `}Select a time to listen.</div>
          <ul className="mt-gaps" aria-label="Microphone capture intervals">
            {sample.gaps.map((gap) => (
              <li key={gap.startUs + ":" + gap.endUs + ":" + gap.kind}>
                <button type="button" className="mt-button" disabled={!loaded || error}
                  onClick={() => { seek(gapPreroll(gap.startUs)); play(); }}>
                  <Icon name="play" size={12} />
                  <span>{micTestTime(gap.startUs)}</span>
                  <span className="faint">{gap.kind === "tail" ? "End padding" : "Capture gap"}</span>
                  <span>{Math.round((gap.endUs - gap.startUs) / 1_000)} ms</span>
                </button>
              </li>
            ))}
          </ul>
        </>
      )}
    </>
  );
}

export function MicTestPanel({ micName, status, onStart, onCancel, onClose }: {
  micName: string | null;
  status: MicTestStatus;
  onStart: () => void;
  onCancel: () => void;
  onClose: () => void;
}) {
  const heading = useRef<HTMLHeadingElement>(null);
  useEffect(() => heading.current?.focus(), []);
  const storedName = status.kind === "ready" ? status.sample.deviceName : micName;
  return (
    <section className="mt-panel" id="mic-test-panel" aria-labelledby="mic-test-heading">
      <div className="mt-top">
        <h2 id="mic-test-heading" ref={heading} tabIndex={-1}><Icon name="mic" size={15} />Test mic</h2>
        <button type="button" className="mt-button" aria-label="Close mic test" title="Close mic test / Esc" onClick={onClose}>
          <Icon name="close" size={13} />Close
        </button>
      </div>
      <div className="mt-device"><span className="faint">Device</span> <b>{storedName ?? "No microphone"}</b></div>
      {status.kind === "recording" ? (
        <div className="mt-recording">
          {status.cancelling ? <span role="status">Cancelling microphone test</span> : <Countdown startedAt={status.startedAt} />}
          <button type="button" className="mt-button" onClick={onCancel} disabled={status.cancelling}>Cancel</button>
          {status.cancelError && <p role="alert">{status.cancelError}</p>}
        </div>
      ) : (
        <>
          {status.kind === "ready" && (status.sample.durationUs > 0 ? <TestResult sample={status.sample} /> : <p role="alert">No microphone audio was captured.</p>)}
          {status.kind === "failed" && <p role="alert">{status.error}</p>}
          {status.kind === "idle" && <p className="faint">Say a sentence at your usual volume. The sample stays on this computer.</p>}
          <div className="mt-actions">
            <button type="button" className="mt-button mt-primary" disabled={!micName} onClick={onStart}>
              <Icon name="mic" size={14} />{status.kind === "ready" ? "Record again" : "Record 5 seconds"}
            </button>
          </div>
        </>
      )}
    </section>
  );
}
