import { invoke } from "@tauri-apps/api/core";

export const MIC_TEST_MS = 5_000;
const PREROLL_US = 400_000;

export type MicTestGap = { startUs: number; endUs: number; kind: "gap" | "tail" };
export type MicTestResult = {
  deviceName: string;
  wavBase64: string;
  durationUs: number;
  peakDbfs: number | null;
  rmsDbfs: number | null;
  quiet: boolean;
  clipped: boolean;
  clippedSamples: number;
  deviceLost: boolean;
  gaps: MicTestGap[];
};

export type MicTestApi = {
  start(deviceId: string | null, durationMs: number): Promise<MicTestResult | null>;
  cancel(): Promise<boolean>;
};

export const desktopMicTest: MicTestApi = {
  start: (deviceId, durationMs) => invoke("start_mic_test", { deviceId, durationMs }),
  cancel: () => invoke("cancel_mic_test"),
};

export function micTestTime(us: number): string {
  const ms = Math.max(0, Math.round(us / 1_000));
  const pad = (n: number, width: number) => String(n).padStart(width, "0");
  return pad(Math.floor(ms / 60_000), 2) + ":" + pad(Math.floor(ms / 1_000) % 60, 2) + "." + pad(ms % 1_000, 3);
}

export const gapPreroll = (startUs: number): number => Math.max(0, startUs - PREROLL_US) / 1_000_000;

export function micTestFlags(sample: MicTestResult): string[] {
  const flags = [];
  if (sample.quiet) flags.push("Low level in this sample");
  if (sample.clipped) flags.push("Peak near clipping");
  if (sample.deviceLost) flags.push("Microphone connection interrupted");
  return flags;
}

/** A local synthetic fixture, including audible context around a fixed gap. */
function fixtureWav(durationMs: number, gap: MicTestGap | undefined): string {
  const rate = 8_000;
  const samples = Math.floor(durationMs * rate / 1_000);
  const bytes = new Uint8Array(44 + samples * 2);
  const view = new DataView(bytes.buffer);
  const id = (offset: number, value: string) => bytes.set([...value].map((c) => c.charCodeAt(0)), offset);
  const u32 = (offset: number, value: number) => view.setUint32(offset, value, true);
  const u16 = (offset: number, value: number) => view.setUint16(offset, value, true);
  id(0, "RIFF"); u32(4, bytes.length - 8); id(8, "WAVE");
  id(12, "fmt "); u32(16, 16); u16(20, 1); u16(22, 1); u32(24, rate); u32(28, rate * 2); u16(32, 2); u16(34, 16);
  id(36, "data"); u32(40, samples * 2);
  for (let i = 0; i < samples; i++) {
    const t = i / rate;
    const inGap = gap && t * 1_000_000 >= gap.startUs && t * 1_000_000 < gap.endUs;
    const envelope = Math.min(1, t * 15, (samples - i) / rate * 15);
    view.setInt16(44 + i * 2, inGap ? 0 : Math.round(1200 * envelope * Math.sin(t * Math.PI * 2 * 330)), true);
  }
  let binary = "";
  for (let i = 0; i < bytes.length; i += 8_192) binary += String.fromCharCode(...bytes.subarray(i, i + 8_192));
  return btoa(binary);
}

export function fakeMicTest(mode: string | null): MicTestApi {
  let pending: { timer: ReturnType<typeof setTimeout>; cancel: () => void } | null = null;
  return {
    start: (deviceId, durationMs) => new Promise<MicTestResult | null>((resolve, reject) => {
      const timer = setTimeout(() => {
        pending = null;
        if (mode === "error") return reject(new Error("Could not open this microphone."));
        const gap: MicTestGap | undefined = mode === "gap" ? { startUs: 1_860_000, endUs: 2_020_000, kind: "gap" } : undefined;
        resolve({
          deviceName: deviceId === "array" ? "Microphone array" : "Studio mic (USB)",
          wavBase64: fixtureWav(durationMs, gap),
          durationUs: durationMs * 1_000,
          peakDbfs: mode === "clipped" ? -0.1 : -27.4,
          rmsDbfs: mode === "quiet" ? -52.1 : -30.4,
          quiet: mode === "quiet",
          clipped: mode === "clipped",
          clippedSamples: mode === "clipped" ? 11 : 0,
          deviceLost: false,
          gaps: gap ? [gap] : [],
        });
      }, durationMs);
      pending = { timer, cancel: () => resolve(null) };
    }),
    async cancel() {
      if (!pending) return false;
      clearTimeout(pending.timer);
      pending.cancel();
      pending = null;
      return true;
    },
  };
}
