// The PCM imported by the desktop app can be nearly a gigabyte for one game session.
// Read bounded ranges instead of decoding every frame into a second full-size audio buffer.
const HEADER_BYTES = 65536;
const RANGE_BYTES = 4 * 1024 * 1024;
export const PEAKS_PER_SECOND = 100;

function pcmHeader(bytes: ArrayBuffer) {
  const data = new DataView(bytes);
  const tag = (i: number) => String.fromCharCode(...new Uint8Array(bytes, i, 4));
  if (bytes.byteLength < 12 || tag(0) !== "RIFF" || tag(8) !== "WAVE") return null;
  let channels = 0;
  let rate = 0;
  for (let i = 12; i + 8 <= bytes.byteLength; ) {
    const length = data.getUint32(i + 4, true);
    const start = i + 8;
    if (tag(i) === "fmt ") {
      if (length < 16 || start + 16 > bytes.byteLength ||
          data.getUint16(start, true) !== 1 || data.getUint16(start + 14, true) !== 16) return null;
      channels = data.getUint16(start + 2, true);
      rate = data.getUint32(start + 4, true);
    }
    if (tag(i) === "data" && channels > 0 && channels <= 32 && rate >= 8000 && length) {
      return { start, length, channels, rate };
    }
    i = start + length + (length & 1);
  }
  return null;
}

/** Returns null for a codec or server that needs the normal browser decoder. */
export async function readWavPeaks(url: string, signal: AbortSignal): Promise<Float32Array | null> {
  const range = (start: number, end: number) =>
    fetch(url, { signal, headers: { Range: `bytes=${start}-${end}` } });
  const head = await range(0, HEADER_BYTES - 1);
  if (head.status !== 206) {
    await head.body?.cancel();
    return null;
  }
  const fmt = pcmHeader(await head.arrayBuffer());
  if (!fmt) return null;
  const frameBytes = fmt.channels * 2;
  const framesPerBin = Math.max(1, Math.round(fmt.rate / PEAKS_PER_SECOND));
  const contentRange = head.headers.get("content-range");
  const fileSize = Number(contentRange?.match(/\/(\d+)$/)?.[1]);
  const dataLength = Number.isFinite(fileSize) ? Math.min(fmt.length, fileSize - fmt.start) : fmt.length;
  const frames = Math.floor(dataLength / frameBytes);
  const peaks = new Float32Array(Math.ceil(frames / framesPerBin));
  const end = fmt.start + frames * frameBytes;
  let offset = fmt.start;
  let highest = 0;
  while (offset < end) {
    const response = await range(offset, Math.min(end, offset + RANGE_BYTES) - 1);
    if (response.status !== 206) {
      await response.body?.cancel();
      throw new Error("Audio range unavailable");
    }
    const pcm = await response.arrayBuffer();
    const count = Math.floor(pcm.byteLength / frameBytes);
    if (!count) throw new Error("Incomplete audio frame");
    const samples = new Int16Array(pcm, 0, count * fmt.channels);
    const first = (offset - fmt.start) / frameBytes;
    for (let i = 0; i < count; ) {
      const bin = Math.floor((first + i) / framesPerBin);
      const until = Math.min(count, (bin + 1) * framesPerBin - first);
      let peak = peaks[bin]!;
      for (let sample = i * fmt.channels; sample < until * fmt.channels; sample++) {
        peak = Math.max(peak, Math.abs(samples[sample]!));
      }
      peaks[bin] = peak;
      highest = Math.max(highest, peak);
      i = until;
    }
    offset += count * frameBytes;
  }
  if (highest) for (let i = 0; i < peaks.length; i++) peaks[i] = peaks[i]! / highest;
  return peaks;
}
