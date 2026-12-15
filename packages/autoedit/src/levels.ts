/** Loudness in 10 ms steps, in source time: step `i` covers `offsetUs + i * 10 ms`. */
export type Levels = { stepUs: 10000; offsetUs: number; rms: Float32Array; floor: number };

export const LEVEL_STEP_US = 10_000;
/** Lowest silence floor: a dead quiet mic (digital zero between words) still needs a floor. */
const MIN_FLOOR = 0.002;

/** Reads a PCM s16 WAV (M1 writes 48 kHz mono mic and stereo computer sound; other rates and channel
 * counts are handled) into 10 ms RMS steps over all channels. `floor` is the 20th percentile RMS
 * times 2: below it counts as silence. */
export function micLevels(wav: ArrayBuffer, offsetUs: number): Levels {
  return wavLevels(wav, offsetUs);
}

/** Same as `micLevels`, for any track (the computer sound is `system.wav`). */
export function wavLevels(wav: ArrayBuffer, offsetUs: number): Levels {
  const dv = new DataView(wav);
  const tag = (o: number) => String.fromCharCode(dv.getUint8(o), dv.getUint8(o + 1), dv.getUint8(o + 2), dv.getUint8(o + 3));
  if (wav.byteLength < 12 || tag(0) !== "RIFF" || tag(8) !== "WAVE") throw new Error("mic.wav is not a WAV file");
  let rate = 48_000;
  let channels = 1;
  let bits = 16;
  let dataAt = -1;
  let dataLen = 0;
  for (let o = 12; o + 8 <= wav.byteLength; ) {
    const id = tag(o);
    const len = dv.getUint32(o + 4, true);
    if (id === "fmt ") {
      channels = dv.getUint16(o + 10, true);
      rate = dv.getUint32(o + 12, true);
      bits = dv.getUint16(o + 22, true);
    } else if (id === "data") {
      dataAt = o + 8;
      // A recorder that crashed may leave the length at 0 or too large: use what is there.
      dataLen = len === 0 || dataAt + len > wav.byteLength ? wav.byteLength - dataAt : len;
      break;
    }
    o += 8 + len + (len & 1);
  }
  if (dataAt < 0) throw new Error("mic.wav has no data chunk");
  if (bits !== 16) throw new Error(`mic.wav is ${bits}-bit, expected 16-bit`);

  const ch = Math.max(1, channels);
  const frameBytes = 2 * ch;
  const frames = Math.floor(dataLen / frameBytes);
  const perStep = Math.max(1, Math.round((rate * LEVEL_STEP_US) / 1e6));
  const steps = Math.ceil(frames / perStep);
  const rms = new Float32Array(steps);
  for (let s = 0; s < steps; s++) {
    let sum = 0;
    const a = s * perStep;
    const b = Math.min(frames, a + perStep);
    for (let f = a; f < b; f++)
      for (let c = 0; c < ch; c++) {
        const v = dv.getInt16(dataAt + f * frameBytes + c * 2, true) / 32768;
        sum += v * v;
      }
    rms[s] = Math.sqrt(sum / Math.max(1, (b - a) * ch));
  }
  return { stepUs: LEVEL_STEP_US, offsetUs, rms, floor: floorOf(rms) };
}

/** Levels from decoded samples (one array per channel), for files that are not WAV (`.opus`). */
export function sampleLevels(channels: Float32Array[], rate: number, offsetUs: number): Levels {
  const frames = channels.reduce((m, c) => Math.max(m, c.length), 0);
  const ch = Math.max(1, channels.length);
  const perStep = Math.max(1, Math.round((rate * LEVEL_STEP_US) / 1e6));
  const steps = Math.ceil(frames / perStep);
  const rms = new Float32Array(steps);
  for (let s = 0; s < steps; s++) {
    let sum = 0;
    const a = s * perStep;
    const b = Math.min(frames, a + perStep);
    for (const c of channels) for (let f = a; f < b && f < c.length; f++) sum += c[f]! * c[f]!;
    rms[s] = Math.sqrt(sum / Math.max(1, (b - a) * ch));
  }
  return { stepUs: LEVEL_STEP_US, offsetUs, rms, floor: floorOf(rms) };
}

/** The computer sound's floor never goes below this: a quiet hiss or a far notification is not
 * "something playing". */
const MIN_SYSTEM_FLOOR = 0.01;

/** Mic and computer sound as one track for silence: a step is sound when either is above its own
 * floor. Each level is divided by its floor, so the result's floor is 1. Steps outside one track
 * count as that track being quiet. */
export function combineLevels(mic: Levels | null, system: Levels | null): Levels | null {
  if (!mic || !system) return mic ?? system;
  const start = Math.min(mic.offsetUs, system.offsetUs);
  const end = Math.max(mic.offsetUs + mic.rms.length * mic.stepUs, system.offsetUs + system.rms.length * system.stepUs);
  const steps = Math.ceil((end - start) / LEVEL_STEP_US);
  const rms = new Float32Array(steps);
  const sysFloor = Math.max(MIN_SYSTEM_FLOOR, system.floor);
  const at = (l: Levels, i: number) => {
    const j = Math.floor((start + i * LEVEL_STEP_US - l.offsetUs) / l.stepUs);
    return j >= 0 && j < l.rms.length ? l.rms[j]! : 0;
  };
  for (let i = 0; i < steps; i++) rms[i] = Math.max(at(mic, i) / mic.floor, at(system, i) / sysFloor);
  return { stepUs: LEVEL_STEP_US, offsetUs: start, rms, floor: 1 };
}

function floorOf(rms: Float32Array): number {
  if (rms.length === 0) return MIN_FLOOR;
  const sorted = Float32Array.from(rms).sort();
  return Math.max(MIN_FLOOR, (sorted[Math.floor(sorted.length * 0.2)] ?? 0) * 2);
}

const stepRange = (l: Levels, startUs: number, endUs: number): [number, number] => [
  Math.max(0, Math.floor((startUs - l.offsetUs) / l.stepUs)),
  Math.min(l.rms.length, Math.ceil((endUs - l.offsetUs) / l.stepUs)),
];

/** Mean RMS over a source time range (0 outside the recording). */
export function meanLevel(l: Levels, startUs: number, endUs: number): number {
  const [a, b] = stepRange(l, startUs, endUs);
  if (b <= a) return 0;
  let sum = 0;
  for (let i = a; i < b; i++) sum += l.rms[i]!;
  return sum / (b - a);
}

/** Loudest 10 ms step over a source time range (0 outside the recording). */
export function maxLevel(l: Levels, startUs: number, endUs: number): number {
  const [a, b] = stepRange(l, startUs, endUs);
  let m = 0;
  for (let i = a; i < b; i++) m = Math.max(m, l.rms[i]!);
  return m;
}

/** Quiet stretches of at least `minUs`, in source time, from the levels alone. */
export function quietRanges(l: Levels, minUs: number): Array<{ startUs: number; endUs: number }> {
  const out: Array<{ startUs: number; endUs: number }> = [];
  let start = -1;
  const flush = (end: number) => {
    if (start >= 0 && (end - start) * l.stepUs >= minUs)
      out.push({ startUs: l.offsetUs + start * l.stepUs, endUs: l.offsetUs + end * l.stepUs });
    start = -1;
  };
  for (let i = 0; i < l.rms.length; i++) {
    if (l.rms[i]! < l.floor) {
      if (start < 0) start = i;
    } else flush(i);
  }
  flush(l.rms.length);
  return out;
}

/** Sound shorter than this inside a pause is a word edge or a click, not something playing. */
const MIN_LOUD_US = 100_000;

/** Where sound plays inside `[startUs, endUs]`: the start of the first loud run and the end of the
 * last one (runs of at least 100 ms), or null when it is quiet throughout. */
export function loudEdges(l: Levels, startUs: number, endUs: number): { firstUs: number; lastUs: number } | null {
  const [a, b] = stepRange(l, startUs, endUs);
  const need = Math.ceil(MIN_LOUD_US / l.stepUs);
  let first = -1;
  let last = -1;
  let run = 0;
  for (let i = a; i < b; i++) {
    if (l.rms[i]! >= l.floor) {
      run++;
      if (run === need) {
        if (first < 0) first = i - need + 1;
      }
      if (run >= need) last = i + 1;
    } else run = 0;
  }
  if (first < 0) return null;
  return { firstUs: l.offsetUs + first * l.stepUs, lastUs: l.offsetUs + last * l.stepUs };
}
