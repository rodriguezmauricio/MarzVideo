# The Director: a smart, directable AI edit (2026-12-01)

Owner's complaint (1 Dec): the AI edit "just cuts on my voice and adds a few stupid zooms", he cannot check it, cannot direct it, and the panel has only toggles. The voice cuts are good and stay as they are.

## Why it was weak

- The AI saw words and click clusters only. No click clusters, no zooms. Every zoom was a click zoom whose rect came from the clicks, chosen only when the speech mentioned them.
- One style, no way to say what he wants, no reason shown for any decision.
- Zoom motion was fixed (0.4 s smooth ease).

## Goals

1. Edit styles he can pick (serious, dynamic, calm, funny, product demo) with dials for energy, zoom depth, zoom motion, silence length and pace.
2. The AI knows what happens on screen, not only what is said.
3. He can direct it in his own words, see every decision with its reason, remove one, edit one by hand, and rerun.

## Non-goals and anti-goals

- No pixels, frames, file paths or screen text leave the machine (the provider design's promise). The screen is described to the AI as numbers and plain words ("a medium area at bottom-right changes").
- No new `project.marz` fields that break old projects: everything is optional under `edits.ai`.
- No chat with the AI (design system rule 12). The text box is one standing instruction, not a conversation.

## Design

| Part | Where | What |
|---|---|---|
| Styles and dials | `packages/autoedit/src/direction.ts` | five styles, energy to a zoom budget, depth to a zoom width, motion to ease curve and length, gap to the silence length |
| Screen scan | `crates/export/src/scan.rs`, `src-tauri/src/screen.rs`, `packages/autoedit/src/screen.ts` | FFmpeg gray pictures at 2 per second, changed 12 px cells as numbers, cached in `cache/screen-scan.json`; the digest finds changes (dialog, typing) and page changes |
| Candidates | `packages/autoedit/src/activity.ts` | click clusters (`k#`), single clicks (`l#`), cursor rests (`d#`), changes on screen (`c#`) |
| Prompt and answer | `packages/autoedit/src/ai/*` | style, dials and the owner's words go in; zooms may have no words (a silent change); `emphasis` punch-ins on speech (jokes, claims) land on the cursor; every pick has a `why` |
| Build | `packages/autoedit/src/build.ts` | energy budget, no overlaps, a zoom never spans a page change, motion from the dial |
| Panel | `apps/desktop/src/director/*` | Director tab (D): style, direction box, dials, decisions list (jump, Edit, Remove), Include toggles |
| Per zoom | `Inspector.tsx` | Amount row (Subtle, Medium, Deep) and a Snap motion |

Format changes (all optional, old files load unchanged): `edits.ai.direction`, `edits.ai.lastRun.direction`, `zoom.why`, `cut.why`, zoom easing `easeOutCubic`. Old apps read an unknown easing as smooth.

## Approaches considered

1. **Send screenshots to the AI.** Most accurate about content, but breaks the no-pixels promise and costs tokens and time. Parked as an opt-in later.
2. **Events only** (clicks, cursor rests, keys). Cheap, but blind to what appears on screen without a click. Kept as the fallback when there is no scan (browser, no FFmpeg).
3. **Local screen scan plus events, text-only prompt** (chosen). Content-aware, private, quick (decoding runs several times faster than real time), testable here.

## Left open

- Not run on Windows: the Tauri command and a real take through the Director. Rust logic and the FFmpeg scan are tested here.
- The thresholds (a cell counts from a mean change of 5 of 255, a page change from 40 percent of cells) come from synthetic clips, not his takes. Tune on a real take.
- Style tone texts are English; his speech is Portuguese and English. The AI handles both, the prompt says so.
