import { describe, expect, it } from "vitest";
import { allDayMbPerHour, allDaySize, allDaySizeLine, pausedForLine } from "./allDay";
import { defaultSetup, loadSetup, recordOptions, type Monitor } from "./recorderStore";

const M: Monitor = { index: 0, name: "Display 1", x: 0, y: 0, width: 1920, height: 1080, scale: 1 };

function memStorage(init: Record<string, string> = {}): Storage {
  const m = new Map(Object.entries(init));
  return {
    get length() {
      return m.size;
    },
    clear: () => m.clear(),
    getItem: (k) => m.get(k) ?? null,
    key: (i) => [...m.keys()][i] ?? null,
    removeItem: (k) => void m.delete(k),
    setItem: (k, v) => void m.set(k, v),
  };
}

describe("all day size", () => {
  it("fits 720p and keeps sides even, like the engine", () => {
    expect(allDaySize(1920, 1080)).toEqual({ width: 1280, height: 720 });
    expect(allDaySize(1920, 1200)).toEqual({ width: 1152, height: 720 });
    expect(allDaySize(801, 601)).toEqual({ width: 800, height: 600 });
    expect(allDaySize(1, 1)).toEqual({ width: 2, height: 2 });
  });

  it("estimates from the 29 Nov measurement", () => {
    expect(allDayMbPerHour(1920, 1080, true)).toBe(96);
    expect(allDayMbPerHour(1920, 1080, false)).toBe(75);
    expect(allDayMbPerHour(640, 360, true)).toBe(40); // a small region: 19 MB screen
    expect(allDayMbPerHour(64, 64, false)).toBe(10); // never under 10 MB of screen
    expect(allDayMbPerHour(1920, 1080, true, true)).toBe(125); // plus the computer sound
  });

  it("says it per hour and per 8 hour day", () => {
    expect(allDaySizeLine(1920, 1080, true)).toBe("About 96 MB per hour, 0.8 GB per 8 hours");
    expect(allDaySizeLine(3840, 2160, false)).toBe("About 75 MB per hour, 0.6 GB per 8 hours");
  });

  it("names the rule that paused it", () => {
    expect(pausedForLine("bank")).toBe('Paused: "bank" is in front. Recording resumes when it leaves.');
  });
});

describe("all day setup", () => {
  it("is off by default and in setups saved before it existed", () => {
    expect(defaultSetup(M).allDay).toBe(false);
    const old = JSON.stringify({ ...defaultSetup(M), allDay: undefined });
    expect(loadSetup(memStorage({ "marz.recorder.setup.0.1920x1080": old }), M).allDay).toBe(false);
  });

  it("comes back when saved on", () => {
    const on = JSON.stringify({ ...defaultSetup(M), allDay: true });
    expect(loadSetup(memStorage({ "marz.recorder.setup.0.1920x1080": on }), M).allDay).toBe(true);
  });

  it("sends no camera, key log or checklist, but keeps the computer sound", () => {
    const s = { ...defaultSetup(M), allDay: true, cameraOn: true, cameraId: "cam", systemAudio: true, logKeys: true, checklist: "Intro\nDemo", micId: "mic" };
    const o = recordOptions(s, M);
    expect(o.allDay).toBe(true);
    expect([o.cameraId, o.systemAudio, o.logKeys, o.checklist]).toEqual([null, true, false, []]);
    expect(o.micId).toBe("mic");
    const normal = recordOptions({ ...s, allDay: false }, M);
    expect([normal.cameraId, normal.systemAudio, normal.logKeys, normal.checklist.length]).toEqual(["cam", true, true, 2]);
  });
});
