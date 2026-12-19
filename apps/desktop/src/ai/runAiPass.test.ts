import { AiProviderError, FakeProvider, type AiProvider, type Levels } from "@marz/autoedit";
import { aiEdits, checklistItems, parseProject, parseTranscript, type Project, type Transcript, type Word } from "@marz/format";
import { addCut, History, importLiveChecklist } from "@marz/timeline";
import { describe, expect, test, vi } from "vitest";
import { runAiPass, statusText, TranscribeFailure, type AiPassDeps, type AiStatus } from "./runAiPass";

const ms = (n: number) => n * 1000;
const S = 1_000_000;

function project(withMic = true): Project {
  return parseProject({
    version: 1, id: "p", name: "n", createdAt: "2026-11-19T00:00:00Z", durationUs: 20 * S,
    source: { width: 1920, height: 1080, fps: 30 },
    tracks: {
      screen: { file: "screen.mp4", offsetUs: 0 },
      ...(withMic ? { mic: { file: "mic.wav", offsetUs: 0, volume: 1, muted: false } } : {}),
    },
    output: { width: 1920, height: 1080, fps: 30 },
  });
}

/** "Agora a gente vai, agora a gente vai abrir o menu. [3 s] Tipo, é simples." */
function transcript(): Transcript {
  const texts = "Agora a gente vai, agora a gente vai abrir o menu.".split(" ");
  const words: Word[] = texts.map((text, i) => ({ id: `w${i + 1}`, text, startUs: ms(500 + i * 400), endUs: ms(800 + i * 400), p: 0.9 }));
  const after = ["Tipo,", "é", "simples."].map((text, i) => ({ id: `w${12 + i}`, text, startUs: ms(8000 + i * 400), endUs: ms(8300 + i * 400), p: 0.9 }));
  return parseTranscript({ version: 1, engine: "test", mic: { bytes: 1, modifiedAt: "x" }, sections: [{ startUs: 0, endUs: 20 * S, language: "pt" }], words: [...words, ...after] });
}

/** Levels with voice exactly under the transcript words. */
function levelsFor(t: Transcript | null): Levels {
  const rms = new Float32Array(2000).fill(0.0005);
  for (const w of t?.words ?? []) for (let i = w.startUs / 10_000; i < w.endUs / 10_000; i++) rms[i] = 0.2;
  return { stepUs: 10000, offsetUs: 0, rms, floor: 0.01 };
}

function deps(over: Partial<AiPassDeps> = {}, t: Transcript | null = transcript()): AiPassDeps & { statuses: AiStatus[] } {
  const statuses: AiStatus[] = [];
  return {
    history: new History(project()),
    events: [],
    provider: new FakeProvider(0),
    transcribe: async (onPct) => onPct(1),
    readTranscript: async () => t,
    readLevels: async () => levelsFor(t),
    onStatus: (s) => statuses.push(s),
    signal: new AbortController().signal,
    now: () => new Date("2026-11-19T00:00:00Z"),
    statuses,
    ...over,
  };
}

describe("runAiPass", () => {
  test("Record more: only the new part is sent and edited, earlier AI edits stay as they were", async () => {
    // First pass over part 1 (the whole take then).
    const d1 = deps();
    await runAiPass(d1);
    const before = d1.history.current.edits.cuts.filter((c) => c.origin === "ai");
    expect(before.length).toBeGreaterThan(0);
    // Part 2 starts at 10 s: its words are the transcript moved 10 s on, ids pN-.
    const t = transcript();
    const p2 = t.words.map((w) => ({ ...w, id: `p2-${w.id}`, startUs: w.startUs + 10 * S, endUs: w.endUs + 10 * S }));
    const both = { ...t, words: [...t.words.filter((w) => w.startUs < 10 * S), ...p2.filter((w) => w.endUs <= 20 * S)] };
    const sent: string[][] = [];
    const d2 = deps(
      {
        history: d1.history,
        fromUs: 10 * S,
        provider: { name: "spy", model: "m", editPass: async (input, sig) => (sent.push(input.words.map((w) => w.id)), new FakeProvider(0).editPass(input, sig)) },
      },
      both,
    );
    await runAiPass(d2);
    expect(sent.flat().every((id) => id.startsWith("p2-"))).toBe(true);
    const after = d2.history.current.edits.cuts.filter((c) => c.origin === "ai");
    // Earlier cuts stay (ending at the join at the latest).
    expect(after.filter((c) => c.startUs < 10 * S)).toEqual(before.filter((c) => c.startUs < 10 * S).map((c) => ({ ...c, endUs: Math.min(c.endUs, 10 * S) })));
    expect(after.some((c) => c.startUs >= 10 * S && c.reason === "mistake")).toBe(true);
  });

  test("runs transcribe, rules, ai, apply in order", async () => {
    const order: string[] = [];
    const d = deps({
      transcribe: async (onPct) => {
        order.push("transcribe");
        onPct(0.5);
      },
      readTranscript: async () => (order.push("read"), transcript()),
      provider: { name: "spy", model: "m", editPass: async (input, s) => (order.push(`ai:${input.words.length}`), new FakeProvider(0).editPass(input, s)) },
    });
    const applySpy = vi.spyOn(d.history, "apply");
    const out = await runAiPass(d);
    expect(order).toEqual(["transcribe", "read", "ai:14"]);
    expect(applySpy).toHaveBeenCalledTimes(1);
    expect(out.warnings).toEqual([]);
    const p = d.history.current;
    expect(p.edits.cuts.some((c) => c.reason === "mistake")).toBe(true); // the restarted sentence
    expect(p.edits.cuts.some((c) => c.reason === "silence")).toBe(true); // the 3 s gap
    expect(p.edits.ai?.lastRun).toMatchObject({ provider: "spy", languages: ["pt"] });
    expect(d.statuses.map((s) => s.step)).toEqual(["transcribing", "transcribing", "editing", "done"]);
    expect(statusText(d.statuses.at(-1)!)).toMatch(/^AI edit: \d+ cuts, captions\. Ctrl\+Z undoes it$/);
  });

  test("open checklist topics found in the transcript are covered in the same undo step", async () => {
    const withList = importLiveChecklist([
      { tUs: 0, type: "checklist", op: "list", items: [{ id: "c1", text: "Abrir o menu" }, { id: "c2", text: "Preço anual" }] },
    ])(project());
    const d = deps({ history: new History(withList) });
    await runAiPass(d);
    expect(checklistItems(d.history.current)).toEqual([
      { id: "c1", text: "Abrir o menu", atUs: ms(500 + 8 * 400), by: "transcript" },
      { id: "c2", text: "Preço anual", atUs: null },
    ]);
    d.history.undo();
    expect(checklistItems(d.history.current)[0]!.atUs).toBeNull();
  });

  test("skips transcription when there is no transcribe step and still uses the transcript", async () => {
    const d = deps({ transcribe: null });
    await runAiPass(d);
    expect(d.statuses[0]!.step).toBe("editing");
    expect(d.history.current.edits.cuts.length).toBeGreaterThan(0);
  });

  test("provider failure still applies rule cuts and captions and warns", async () => {
    const failing: AiProvider = { name: "claude-code", model: "sonnet", editPass: async () => { throw new AiProviderError("notSignedIn", "x"); } };
    const d = deps({ provider: failing });
    const out = await runAiPass(d);
    expect(out.warnings).toEqual(["Claude Code is not signed in. Open it once and sign in."]);
    const reasons = d.history.current.edits.cuts.map((c) => c.reason);
    expect(reasons).toContain("silence");
    expect(reasons).not.toContain("mistake");
    expect(d.statuses.at(-1)).toMatchObject({ step: "done", captions: true });
  });

  test.each([
    ["noKey", "No Anthropic API key saved. Add it in Settings. Mistakes and AI zooms were skipped."],
    ["badKey", "The Anthropic API key was refused. Check it in Settings. Mistakes and AI zooms were skipped."],
    ["unreachable", "The local AI did not answer. Check its address in Settings. Mistakes and AI zooms were skipped."],
    ["failed", "The AI step failed. Mistakes and AI zooms were skipped."],
  ] as const)("a %s provider failure warns and keeps the rule cuts", async (kind, sentence) => {
    const failing: AiProvider = { name: "anthropic", model: "claude-opus-5-5", editPass: async () => { throw new AiProviderError(kind, "x"); } };
    const d = deps({ provider: failing });
    const out = await runAiPass(d);
    expect(out.warnings).toEqual([sentence]);
    expect(d.history.current.edits.cuts.map((c) => c.reason)).toContain("silence");
  });

  test("AI off: rules only, no provider call, the off sentence", async () => {
    const d = deps({ provider: null, providerNote: "AI is off in Settings. Only silences and ums were cut." });
    const out = await runAiPass(d);
    expect(out.warnings).toEqual(["AI is off in Settings. Only silences and ums were cut."]);
    expect(d.statuses.some((s) => s.step === "editing")).toBe(false);
    expect(d.history.current.edits.cuts.map((c) => c.reason)).toContain("silence");
    expect(d.history.current.edits.ai?.lastRun?.provider).toBe("none");
  });

  test("a refused AI answer warns with the bad result sentence", async () => {
    const greedy: AiProvider = {
      name: "x", model: "y",
      editPass: async (input) => ({ mistakes: [{ fromWordId: input.words[0]!.id, toWordId: input.words.at(-1)!.id, why: "all" }], contextFillers: [], zooms: [] }),
    };
    const out = await runAiPass(deps({ provider: greedy }));
    expect(out.warnings).toEqual(["AI result looked wrong. Mistakes and AI zooms were skipped."]);
  });

  test("transcription failure cuts silences from levels only and warns", async () => {
    const t = transcript();
    const d = deps({
      transcribe: async () => { throw new TranscribeFailure("noWhisper"); },
      readTranscript: async () => null,
      readLevels: async () => levelsFor(t),
    }, null);
    const out = await runAiPass(d);
    expect(out.warnings).toEqual(["Whisper is missing. Install it or set MARZ_WHISPER. Only silences were cut."]);
    const cuts = d.history.current.edits.cuts;
    expect(cuts.length).toBeGreaterThan(0);
    expect(cuts.every((c) => c.reason === "silence" && c.origin === "ai")).toBe(true);
  });

  test("a rerun without an AI answer keeps the zooms as they were", async () => {
    const d = deps();
    d.history.apply((p) => ({ ...p, edits: { ...p.edits, zooms: [{ id: "ai-zoom-k1", startUs: S, endUs: 3 * S, rect: { x: 0, y: 0, w: 0.5, h: 0.5 }, easeInUs: 1, easeOutUs: 1, easing: "linear", origin: "ai", candidateId: "k1" }] } }));
    const failing: AiProvider = { name: "x", model: "y", editPass: async () => { throw new AiProviderError("usageLimit", "x"); } };
    const out = await runAiPass({ ...d, provider: failing });
    expect(out.warnings).toEqual(["Claude usage limit reached. Rerun later."]);
    expect(d.history.current.edits.zooms.map((z) => z.id)).toEqual(["ai-zoom-k1"]);
  });

  test("closing the project aborts the pass", async () => {
    const ac = new AbortController();
    const d = deps({ signal: ac.signal, provider: new FakeProvider(50) });
    const applySpy = vi.spyOn(d.history, "apply");
    const run = runAiPass(d);
    setTimeout(() => ac.abort(), 5);
    const out = await run;
    expect(applySpy).not.toHaveBeenCalled();
    expect(out.applied).toBe(false);
  });

  test("edits during the run win", async () => {
    const d = deps({ provider: new FakeProvider(30) });
    const run = runAiPass(d);
    // While Claude "thinks", he cuts over the 3 s gap himself.
    await new Promise((r) => setTimeout(r, 5));
    d.history.apply(addCut({ id: "his", startUs: ms(5000), endUs: ms(6000) }));
    await run;
    const cuts = d.history.current.edits.cuts;
    expect(cuts.find((c) => c.id === "his")).toBeDefined();
    expect(cuts.filter((c) => c.origin === "ai").some((c) => c.startUs < ms(6000) && c.endUs > ms(5000))).toBe(false);
    d.history.undo(); // undoes the AI step only
    expect(d.history.current.edits.cuts.map((c) => c.id)).toEqual(["his"]);
  });

  test("no speech gives the nothing status", async () => {
    const empty = parseTranscript({ version: 1, engine: "t", mic: { bytes: 1, modifiedAt: "x" }, sections: [], words: [] });
    const d = deps({}, empty);
    const before = d.history.current;
    const out = await runAiPass(d);
    expect(d.statuses.at(-1)).toEqual({ step: "nothing" });
    expect(statusText(d.statuses.at(-1)!)).toBe("No speech found. Nothing was cut.");
    expect(d.history.current).toBe(before);
    expect(out.applied).toBe(false);
  });

  test("no mic track skips transcription", async () => {
    const transcribe = vi.fn(async () => {});
    const d = deps({ history: new History(project(false)), transcribe, readLevels: async () => null });
    await runAiPass(d);
    expect(transcribe).not.toHaveBeenCalled();
    expect(d.statuses.at(-1)).toEqual({ step: "nothing" });
  });
});

describe("computer sound and his notes", () => {
  /** Computer sound playing 5 s to 7 s, inside the 3 s pause before "Tipo". */
  const pc = (): Levels => {
    const rms = new Float32Array(2000).fill(0);
    for (let i = 500; i < 700; i++) rms[i] = 0.3;
    return { stepUs: 10000, offsetUs: 0, rms, floor: 0.002 };
  };
  // Any cut there: the pause before "Tipo," is cut with the filler (they merge).
  const silenceOver = (p: Project, a: number, b: number) => p.edits.cuts.some((c) => c.startUs < b && c.endUs > a);

  test("the pause is not cut where the computer plays", async () => {
    const d = deps({ readSystemLevels: async () => pc() });
    await runAiPass(d);
    expect(silenceOver(d.history.current, 5 * S, 7 * S)).toBe(false);
    // The quiet pieces around it are still cut.
    expect(silenceOver(d.history.current, ms(7400), ms(7600))).toBe(true);
  });

  test("Listen on mic only cuts it as before", async () => {
    const p = project();
    const d = deps({ history: new History({ ...p, edits: { ...p.edits, ai: { paceUs: 300_000, kinds: { silences: true, fillers: true, mistakes: true, zooms: true, captions: true }, rejected: [], listen: "mic" } } }), readSystemLevels: async () => pc() });
    await runAiPass(d);
    expect(silenceOver(d.history.current, 5 * S, 7 * S)).toBe(true);
  });

  test("no transcript: level cuts hear the computer", async () => {
    const d = deps({ readSystemLevels: async () => pc(), transcribe: async () => { throw new TranscribeFailure("noWhisper"); } }, null);
    d.readLevels = async () => levelsFor(transcript());
    await runAiPass(d);
    expect(silenceOver(d.history.current, 5 * S, 7 * S)).toBe(false);
  });

  test("his notes reach the AI", async () => {
    const p = project();
    let got: string | undefined;
    const d = deps({
      history: new History({ ...p, edits: { ...p.edits, ai: { paceUs: 300_000, kinds: { silences: true, fillers: true, mistakes: true, zooms: true, captions: true }, rejected: [], brief: "Só corta pausas acima de 4 s" } } }),
      provider: { name: "spy", model: "m", editPass: async (input, sig) => ((got = input.brief), new FakeProvider(0).editPass(input, sig)) },
    });
    await runAiPass(d);
    expect(got).toBe("Só corta pausas acima de 4 s");
    // The pause limit from the notes is kept with the AI answer, so the pace slider keeps it.
    expect((aiEdits(d.history.current).lastResult as { minSilenceSec?: number }).minSilenceSec).toBe(4);
  });
});
