import { describe, expect, it } from "vitest";
import { REMINDER_MS, nextReminder, reminderText } from "./reminder";

const MIN = 60_000;

describe("Hide all dot reminders", () => {
  it("says nothing while the mic is on and nothing is paused", () => {
    expect(reminderText(false, false)).toBeNull();
  });

  it("names what is held back, in plain words", () => {
    expect(reminderText(false, true)).toBe("The mic is muted.");
    expect(reminderText(true, false)).toBe("Recording is paused.");
    expect(reminderText(true, true)).toBe("Recording is paused and the mic is muted.");
  });

  it("stays quiet until the state has lasted ten minutes, then repeats every ten", () => {
    const t0 = 1_000_000;
    let last: number | null = null;
    const fired: number[] = [];
    for (let now = t0; now <= t0 + 35 * MIN; now += MIN) {
      const r = nextReminder({ since: t0, lastReminder: last, now });
      if (r) {
        last = now;
        fired.push((now - t0) / MIN);
      }
    }
    expect(fired).toEqual([10, 20, 30]);
    expect(REMINDER_MS).toBe(10 * MIN);
  });

  it("does nothing when nothing is held back", () => {
    expect(nextReminder({ since: null, lastReminder: null, now: 5 * MIN })).toBe(false);
  });
});
