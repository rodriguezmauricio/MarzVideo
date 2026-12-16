import { afterEach, expect, test, vi } from "vitest";
import { readWavPeaks } from "./wavPeaks";

afterEach(() => vi.unstubAllGlobals());

test("tracks peaks across short range responses, stereo channels and a partial last bucket", async () => {
  const samples = new Int16Array(161 * 2);
  samples[1] = -8000;
  samples[2 * 80 + 45] = 16000;
  samples[2 * 160] = 4000;
  const bytes = new Uint8Array(44 + samples.byteLength);
  const view = new DataView(bytes.buffer);
  const tag = (position: number, name: string) => bytes.set(new TextEncoder().encode(name), position);
  tag(0, "RIFF");
  view.setUint32(4, bytes.length - 8, true);
  tag(8, "WAVE");
  tag(12, "fmt ");
  view.setUint32(16, 16, true);
  view.setUint16(20, 1, true);
  view.setUint16(22, 2, true);
  view.setUint32(24, 8000, true);
  view.setUint16(34, 16, true);
  tag(36, "data");
  view.setUint32(40, samples.byteLength, true);
  bytes.set(new Uint8Array(samples.buffer), 44);
  const requests = vi.fn((_url: string, init: RequestInit) => {
    const [, from, to] = /bytes=(\d+)-(\d+)/.exec(new Headers(init.headers).get("Range")!)!;
    const start = Number(from);
    const end = Math.min(Number(to) + 1, start + 101, bytes.length);
    return Promise.resolve(new Response(bytes.slice(start, end), {
      status: 206, headers: { "content-range": `bytes ${start}-${end - 1}/${bytes.length}` },
    }));
  });
  vi.stubGlobal("fetch", requests);
  const peaks = await readWavPeaks("mic.wav", new AbortController().signal);
  expect(Array.from(peaks!)).toEqual([0.5, 1, 0.25]);
  expect(requests.mock.calls.length).toBeGreaterThan(2);
});
