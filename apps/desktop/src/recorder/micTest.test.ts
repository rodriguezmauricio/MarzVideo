import { afterEach, describe, expect, test, vi } from "vitest";
import { fakeMicTest, gapPreroll, MIC_TEST_MS, micTestFlags, micTestTime } from "./micTest";

afterEach(() => vi.useRealTimers());

describe("mic test playback", () => {
  test("gap playback starts before the gap and clamps to the start of the sample", () => {
    expect(gapPreroll(1_860_000)).toBe(1.46);
    expect(gapPreroll(100_000)).toBe(0);
    expect(micTestTime(1_860_000)).toBe("00:01.860");
    expect(micTestTime(59_999_600)).toBe("01:00.000");
  });

  test("the browser fixture has playable PCM and reports capture gaps with source times", async () => {
    vi.useFakeTimers();
    const result = fakeMicTest("gap").start("array", MIC_TEST_MS);
    await vi.advanceTimersByTimeAsync(MIC_TEST_MS);
    const sample = (await result)!;
    expect(sample.deviceName).toBe("Microphone array");
    expect(sample.durationUs).toBe(5_000_000);
    expect(sample.gaps).toEqual([{ startUs: 1_860_000, endUs: 2_020_000, kind: "gap" }]);
    const wave = atob(sample.wavBase64);
    expect(wave.slice(0, 4)).toBe("RIFF");
    expect(wave.slice(8, 12)).toBe("WAVE");
    expect(wave.slice(36, 40)).toBe("data");
    expect(wave.length).toBe(80_044);
    expect(micTestFlags({ ...sample, quiet: true, clipped: true, deviceLost: true })).toEqual([
      "Low level in this sample", "Peak near clipping", "Microphone connection interrupted",
    ]);
  });

  test("cancel discards a pending sample and the next recording can finish", async () => {
    vi.useFakeTimers();
    const api = fakeMicTest(null);
    const pending = api.start("usb", MIC_TEST_MS);
    expect(await api.cancel()).toBe(true);
    expect(await pending).toBeNull();
    expect(await api.cancel()).toBe(false);
    const retry = api.start("usb", MIC_TEST_MS);
    await vi.advanceTimersByTimeAsync(MIC_TEST_MS);
    expect((await retry)?.gaps).toEqual([]);
  });
});
