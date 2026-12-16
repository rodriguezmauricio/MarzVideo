# Marz Recorder — Milestone 1 Design

**Status:** APPROVED by Mauricio on 2026-11-15, as written. Build order steps 1 to 6 are built (2026-11-17); the owner checks in `docs/spikes/2026-11-17-owner-checks.md` are still open. Home and the recorder screens are part of M1 (approved 2026-11-17).
**Date:** 2026-11-15
**Full product spec:** `docs/product-spec.md`

## Intent

Mauricio's current screen recorders are inflexible and slow to work with. Milestone 1 (M1) is the
smallest version of Marz Recorder that replaces them for daily use:

> Record screen + mic + input events → edit zooms and cuts → export MP4.

Everything else in the product spec (camera layouts, drawing, captions, AI checklist, auto-reframe,
archive) comes after M1 is in daily use.

## Goals

- Record screen video, mic audio and an event log as **separate files** on one shared clock.
- Open the recording in an editor with synced playback, a timeline, and editable zoom blocks.
- Auto-suggest zooms from click clusters; user accepts, tweaks or deletes.
- Cut sections out. Export an MP4 (H.264): a 16:9 YouTube preset (1920 x 1080 at the source frame rate, 60 max) and a vertical preset (1080 x 1920 at 30 fps, the 16:9 frame letterboxed). The preset is an export choice; `project.output` does not change.
- Undo/redo and autosave.

## Non-goals for M1

Camera, system audio, live drawing, layout scenes, motion paths, captions, transcription, AI
checklist, noise cancelling, 9:16 reframe, Google Drive archive, light theme, onboarding.
The project format must leave room for all of them (see "Format contract").

## Anti-goals

- Raw tracks are never modified or re-encoded in place. Edits live only in `project.json`.
- Preview and export must not look different from each other.
- No cursor smoothing, ever.

## Constraints

- Windows 11 only. WGC / WASAPI code compiles and runs only on Windows.
- Development happens in two places: cloud sessions (Linux, from the phone) and the local Windows
  machine. Cloud sessions cannot run capture code, so they must only produce work that can be
  tested there (editor, format, timeline, compositor logic).

## Approaches considered

| | Approach | Trade-off |
|---|---|---|
| A | Follow the spec order: capture engine first | Hardest part first, but capture code written in the cloud is untested until run on Windows; the editor waits behind it. |
| **B** | **Contract first, split by where it can be tested** | Format is locked first; editor is built against a sample project anywhere; capture is built on Windows. Both halves only meet at the format. **Chosen.** |
| C | Thin end-to-end slice only on Windows | Fastest to daily use, but cloud sessions contribute almost nothing. |

**Chosen: B, with C's scope discipline** (M1 scope above). Picked by Mauricio on 2026-11-15.

## How the work is split

| Where | What | How it is tested |
|---|---|---|
| Anywhere (cloud or local) | `packages/format` — types + validators for `project.marz` | Unit tests |
| Anywhere | Sample project generator (synthetic `screen.mp4`, `mic.wav`, `events.jsonl`) | Output validates against the format |
| Anywhere | Editor: shell, playback sync, timeline, zoom blocks, auto zoom, cuts, undo/redo | Runs in a plain browser against the sample project (no Tauri call on the browser path); unit + Playwright tests |
| Windows only | Capture engine (Rust): WGC screen, WASAPI mic, input hooks, hotkeys, file writing | Record a real clip; output must validate against the format |
| Windows only | Tauri shell, recorder toolbar, export encode | Manual run on Windows |

Rule: the editor must run in a normal browser with file access behind a small `storage` interface
(Tauri implementation + browser/dev implementation). That is what keeps cloud sessions useful.

## Format contract (`project.marz/` v1)

A folder. The recorder writes the raw files once; the editor only ever writes `project.json`.

```
MyRecording.marz/
  project.json     edits + metadata (editor-owned after creation)
  events.jsonl     input events (recorder-owned, append-only)
  screen.mp4       fragmented MP4, H.264, constant frame rate
  mic.wav          48 kHz PCM
  mic.diagnostics.json optional evidence for inserted microphone silence in a newly stopped regular take
  mic.opus         instead of mic.wav in a closed "All day" part (2026-11-29): Ogg Opus, mono, 48 kbps, same
                   timing (pre-skip). `tracks.mic.file` names whichever the take has; readers use that field.
                   "All day" parts also have a smaller screen.mp4 (fits 1280 x 720, 10 fps) than `source`, like a
                   proxy: crops scale by the media's own size. See docs/superpowers/plans/2026-11-29-all-day.md
  system.wav       optional (2026-11-18): the computer's sound, 48 kHz stereo PCM, starts at t0
  system.opus      instead of system.wav in a closed "All day" part (2026-12-14): Ogg Opus, stereo, 64 kbps,
                   same timing. `tracks.system.file` names whichever the take has; readers use that field.
  camera.mp4       optional (2026-11-18): the webcam, fragmented MP4, H.264, 30 fps constant
  proxies/         optional (2026-11-19): 720p copies of screen.mp4 and camera.mp4, used when the raw files are removed
  archive.json     optional (2026-11-19): archive manifest (path, size, SHA-256 per file), proxies, removed raw files;
                   written only by the app, never by the editor's autosave. See 2026-11-19-archive-proxies-design.md
  transcript.json  optional (M2, 2026-11-19): words from mic.wav, written only by the transcription step
  cache/           optional (2026-11-19): derived files, e.g. mic.clean.wav (noise removed); safe to delete
  parts/N.marz/    optional (2026-11-30, Record more): part N (2, 3, ...) of the video, a normal take folder
                   (its own raw tracks, events.jsonl, project.json, transcript.json); part 1 stays at the root
```

**Parts (added 2026-11-30, Record more, Mauricio's yes; design `2026-11-30-record-more-design.md`):** optional,
`version` stays 1. A project with more than one part has `parts`: one entry per part in time order,
`{ "dir": "" | "parts/N.marz", "startUs", "durationUs", "source", "tracks", "liveImported"? }`. `tracks` are the part's
own tracks (files relative to `dir`); `startUs` is where the part's time 0 lands on the project's time, so its events,
transcript words (ids prefixed `pN-` from part 2 on) and live zooms are shifted by it. With `parts`, the top-level
`durationUs` is the total and the top-level `tracks` name the joined copies in `cache/joined/` (screen, camera, mic,
computer sound; mic, computer sound and camera at `offsetUs` 0), made by the app from the parts and safe to delete.
Raw files of every part are never touched. Projects without `parts` are one part, as before.

**Time:** every timestamp is an integer number of **microseconds since recording start** (`tUs`),
taken from one monotonic clock (QueryPerformanceCounter). Each track records its own `offsetUs`
(when its first sample landed on that clock) so tracks can be aligned exactly.

**Computer sound (added 2026-11-18, Mauricio's yes):** `tracks.system` is optional and has the mic's
shape. The recorder writes it only when "Computer sound" is on (WASAPI loopback on the default output
device). Loopback sends nothing while nothing plays, so `system.wav` starts at t0 (`offsetUs` 0) and quiet
stretches are silence. Preview plays it and export mixes it with the mic at full level. Older projects
have no `tracks.system` and open as before; `version` stays 1.

**Camera (added 2026-11-18, Mauricio's yes; design `2026-11-18-camera-track-design.md`):** `tracks.camera`
is optional: `{ "file": "camera.mp4", "offsetUs", "width", "height", "fps" }`. The recorder writes it only
when the camera is on; `camera.mp4` is never mirrored or burned into `screen.mp4`. `offsetUs` is when its
first frame was taken on the recording clock (the device timestamp; the camera's own delay is 0 until the
owner clap check measures it). The file is 30 fps constant: the camera often delivers fewer frames in dim
light and the last one is repeated, as for the screen. `edits.camera` is optional too, missing means
`{ "visible": true, "mirror": true, "pip": { "corner": "bottomRight", "widthFrac": 0.22, "marginFrac": 0.03,
"shape": "rect" }, "scenes": [] }`. `corner` is `topLeft`, `topRight`, `bottomLeft` or `bottomRight`;
`widthFrac` is the camera width as a share of the output width (S 0.16, M 0.22, L 0.30); `scenes` is reserved
for timed layouts and kept as is. Preview and export draw the camera last, aspect kept, mirrored when set,
1px paper border; zooms move the screen only. Older projects open as before; `version` stays 1.
Optional `pip.x`, `pip.y` (added 2026-11-19, canvas editing, design `2026-11-19-canvas-editing-design.md`): the
bubble's left and top as shares of the output width and height after a drag on the preview; missing means the
bubble sits in `corner` (which still picks the side column's side). Older builds ignore them and draw the corner.

**Camera extras (added 2026-11-19, owner's pre-approval; design `2026-11-19-camera-extras-design.md`, on top of
`2026-11-19-camera-layouts-design.md`):** all optional, `version` stays 1.
- `edits.camera.pip.shape` gains `"star"` and `"custom"`; scene `layout` gains `"float"` (floating 9:16). Older builds draw
  an unknown shape as `rect` and read an unknown layout as `pip`, keeping the raw value on save.
- `edits.camera.customMask`: `{ "name", "points": [x0, y0, x1, y1, ...] }`, an imported SVG outline flattened to 3 to 512
  points in the unit box (0..1). Numbers only: no SVG text, no file reference. A broken one is kept and ignored.
- `edits.camera.transitions`: `[ { "from", "to", "durationUs", "easing", "morph", "path": { "c1": [u, v], "c2": [u, v] } } ]`,
  one switch preset per layout pair (the later entry wins), used by every switch between them, live ones included.
  `durationUs` 100000 to 3000000 (default 400000), `easing` `linear` | `easeInOutCubic` | `easeInCubic` | `easeOutCubic`,
  `morph` `blend` | `end`, `path` optional (control points relative to the start-to-end camera centre segment). Unknown
  easing or morph read as the default and are kept; entries this build cannot read are kept as they are.
- `events.jsonl` `layout` lines may carry `"float"` (Ctrl+Shift+5).

**AI editing (M2, added 2026-11-19, Mauricio's yes 2026-11-17; design `2026-11-17-milestone-2-ai-editing-design.md`):**
- `transcript.json` is derived and regenerable, written by the transcription step only (`transcript.json.tmp`
  then a rename), never by the editor: `{ "version": 1, "engine", "mic": { "bytes", "modifiedAt" }, "sections":
  [ { "startUs", "endUs", "language" } ], "words": [ { "id": "w1", "text", "startUs", "endUs", "p" } ] }`. Times are
  source time (`tracks.mic.offsetUs` added). `mic` is the size and modified time of `mic.wav` when it was made;
  a transcript whose stamp no longer matches is made again.
- Cuts gain `origin` (`"manual"` when absent, or `"ai"`) and `reason` (`"silence"`, `"filler"`, `"mistake"`).
  AI cuts also carry `fromWordId` and `toWordId` (the words they cover; for a silence the words on each side,
  `"^"` before the first word, `"$"` after the last), so a deleted one is remembered by what it covers.
- Zoom `origin` gains `"ai"`, with `candidateId` (`k1..kN`, the click cluster it was picked from).
- `edits.captions` (optional): `{ "overrides": { "w12": "Marz" }, "hidden": ["w40"] }`. Burn-in is an export
  choice, not stored.
- Captions editor (2026-11-19), two more optional fields in `edits.captions`: `breaks` (`{ "w57": "split", "w80":
  "join" }`: a caption always / never starts at that word) and `styles` (per export preset, `{ "youtube": { "style":
  "inkBand" | "paperBand" | "accentBand" | "plain", "size": "S" | "M" | "L", "position": "top" | "middle" | "bottom",
  "highlight": bool } }`, every field optional, missing = the preset default). Unknown values are ignored and kept on
  save. Details: `2026-11-19-captions-editor-design.md`.
- `edits.ai` (optional): `{ "paceUs": 300000, "kinds": { "silences", "fillers", "mistakes", "zooms", "captions" },
  "rejected": [ { "kind": "cut", "reason", "fromWordId", "toWordId" } | { "kind": "zoom", "candidateId" } ],
  "lastRun": { "at", "provider", "model", "languages" }, "lastResult": { "mistakes", "contextFillers", "zooms" } }`.
  Added 2026-12-15 (his ask: the AI must hear the computer sound and follow his direction): optional `"listen": "mic" | "both"`
  (what counts as sound for silence cuts; missing = "both", mic and computer sound), optional `"brief"` (his notes, sent to the
  AI), `lastResult` may hold `"keeps"` (word ranges never cut) and `"minSilenceSec"`, and an AI cut may carry `"why"` (a few
  words). Older builds keep these on save.
- Imported video: optional `source.origin: "import"` marks a managed MP4 project. Its original mixed audio, when present, uses the editor audio track container with denoise off on first open. There is no separate system or microphone track in an imported mix, and older projects without the marker still behave as recordings.
- AI review: cuts and zooms with `origin: "ai"` can carry optional `disabled: true`. They remain editable project items and have no effect on saved playback, captions or export while excluded. Absence means included. Optional `edits.ai.excludedEditKeys` remembers stable, kind-prefixed edit IDs through reruns and kind changes. Comparison is transient editor state.
- Smart vertical (2026-11-19, owner's overnight pre-approval; design `2026-11-19-smart-vertical-design.md`): `edits.vertical`
  (optional) `{ "framing": "follow" | "fit", "cameraSlot": "top" | "bottom", "holds": [ { "id", "startUs", "endUs", "x" } ] }`.
  Missing = follow, slot from the camera corner, no holds; unknown values read as the default and are kept on save. `x` is the
  9:16 window's centre as a share of the screen width (source time like every edit).
- Background and frame (2026-11-19, owner's pre-approval; design `2026-11-19-background-frame-design.md`): `edits.background`
  (optional) `{ "style": "off" | "ink" | "paper" | "glow" | "grid", "padding": "S" | "M" | "L", "corners": "square" | "round",
  "shadow": bool }`. Missing = off (the screen fills the frame, as before); a missing or unknown field reads as its default
  (padding M, corners round, shadow on) and the raw object is kept on save. One background per project.
  Image, blur and gradient (2026-11-19, design `2026-11-19-background-image-blur-design.md`): `style` also takes `"gradient" | "image" |
  "blur"`; optional `"gradient": "ink-accent" | "ink-paper" | "paper-accent"` (missing or unknown = ink-accent) and `"image":
  "assets/<name>.jpg|jpeg|png"` (a path inside the project folder; anything else reads as no image). An older build reads the new styles as
  off. New optional folder `assets/` in the `.marz` folder, written only by the app (the picked image, named `background-<8 hex of
  SHA-256>.<ext>`); raw tracks are never touched.
- Tolerant readers: an unknown zoom or cut `origin` reads as `"manual"`, an unknown `easing` as
  `"easeInOutCubic"`, an unknown cut `reason` as none; the original value is written back on save unless the
  editor changed that field. Older projects open as before; `version` stays 1.

**Audio cleanup (added 2026-11-19, owner's overnight pre-approval; design `2026-11-19-audio-cleanup-design.md`):**
`tracks.mic` / `tracks.system` `volume` (gain, 1 = 100%) and `muted` are edited in the inspector. `edits.audio` is
optional: `{ "denoise": true, "normalize": true, "mic": { "fadeInUs": 0, "fadeOutUs": 0 }, "system": { "fadeInUs": 0,
"fadeOutUs": 0 } }`; a missing block or key means these defaults (noise removal and -14 LUFS loudness on, no fades), a
broken value reads as its default. Fades are in output time (from the start / to the end of the export), linear, per
track, after the volume. Derived and regenerable, may be deleted: `cache/mic.clean.wav` (the mic after noise removal,
same length, mono 16-bit 48 kHz) and `cache/mic.clean.json` (`{ "version": 1, "filter", "mic": { "bytes", "modifiedMs" } }`,
the `mic.wav` and filter that made it; a mismatch means it is made again). Raw tracks stay untouched; `version` stays 1.

**Coordinates:** in events, pixels in the captured source frame (origin top-left). In edits,
normalized 0–1 relative to the source frame, so edits survive resolution/proxy changes.

### Microphone evidence

A regular take with a microphone can include `mic.diagnostics.json`. Its version 1 fields are
`sampleRate`, `frames` (final WAV frame count), `offsetUs`, `deviceLost`, and `padding`.
Each padding interval gives `startFrame` and `endFrame` in the final WAV and `startUs` and
`endUs` on that take's clock, all half-open. `kind: "gap"` is silence inserted between packets.
`kind: "tail"` is silence appended when finishing the file. The sidecar records inserted audio
only. A gap does not identify a microphone or driver fault, and silence captured from the
microphone is not an inserted gap. Earlier projects, imports and All day takes can lack this file.

### Imported MP4 projects

An imported MP4 produces a regular managed v1 project without modifying the selected file. The
project stores video-only H.264 in `screen.mp4` and, when there is an audio stream, uses the mixed
audio in `mic.wav` for playback and transcription. Both tracks share the same starting clock.
When an audio track extends beyond the picture, the video holds its boundary frame.
`source.origin: "import"` distinguishes imported projects on Home. Imported video has
`source.cursor: "baked"`, a header-only event log, and mic noise removal off by default.
Importing does not start AI editing. A cancelled or failed import does not publish a project.

### `events.jsonl` — one JSON object per line

```jsonl
{"type":"header","version":1,"source":{"width":2560,"height":1440,"fps":60},"startedAt":"2026-11-15T19:00:00Z"}
{"tUs":16000,"type":"cursor","x":1203,"y":644}
{"tUs":812000,"type":"click","button":"left","state":"down","x":1203,"y":644}
{"tUs":903000,"type":"click","button":"left","state":"up","x":1203,"y":644}
{"tUs":4100000,"type":"zoom","presetId":"p1","action":"in"}
{"tUs":9000000,"type":"pause"}
{"tUs":9000000,"type":"resume"}
```

- `cursor` is sampled at most once per captured frame, only when the position changes.
- The cursor is **not** drawn into `screen.mp4`; it is rendered from this log (sprite capture is
  post-M1; M1 uses a standard arrow sprite).
- Readers must ignore unknown `type` values. That is how later features (layout, stroke, key,
  checklist) get added without a version bump.
- A crash can leave a half-written last line; readers must drop an unparseable final line.
- Live drawing (2026-11-19, `2026-11-19-live-drawing-design.md`) adds `draw` lines:
  `{"tUs":..,"type":"draw","op":"add","id":"s1","startUs":..,"stroke":{"tool","color","width","points"[,"text"]}}`,
  `{"op":"remove","id":"s1"}` and `{"op":"clear"}`; points and width in captured-frame pixels.
- AI checklist (2026-11-19, `2026-11-19-ai-checklist-design.md`) adds `checklist` lines: once at the start
  `{"tUs":..,"type":"checklist","op":"list","items":[{"id":"c1","text":"Pricing page"}]}`, then per covered topic
  `{"tUs":..,"type":"checklist","op":"tick","id":"c1","atUs":..,"by":"auto"|"ai"|"hand"}` (`atUs`: when it was said).
- Live hide cursor (2026-11-19, `2026-11-19-live-hide-cursor-design.md`) adds `cursorHidden` lines:
  `{"tUs":..,"type":"cursorHidden","hidden":true|false}` (the cursor is hidden in the video from `tUs` on; only changes
  are logged). The editor turns them into Cursor lane blocks once and sets `edits.cursor.liveImported`.
- Keypress log (2026-11-19, opt-in "Log shortcuts", `2026-11-19-keypress-overlay-design.md`) adds `key` lines:
  `{"tUs":..,"type":"key","keys":["Ctrl","Shift","S"]}` (held modifiers in the order Ctrl, Alt, Shift, Win, then the key).
  Only shortcuts and named keys (Enter, Esc, Tab, arrows...), never typed text, never in a password field.

### `project.json`

```json
{
  "version": 1,
  "id": "uuid",
  "name": "My Recording",
  "createdAt": "2026-11-15T19:00:00Z",
  "durationUs": 63500000,
  "source": { "width": 2560, "height": 1440, "fps": 60 },
  "tracks": {
    "screen": { "file": "screen.mp4", "offsetUs": 0 },
    "mic":    { "file": "mic.wav", "offsetUs": 12400, "volume": 1, "muted": false },
    "system": { "file": "system.wav", "offsetUs": 0, "volume": 1, "muted": false },
    "camera": { "file": "camera.mp4", "offsetUs": 9859, "width": 1280, "height": 720, "fps": 30 }
  },
  "output": { "width": 1920, "height": 1080, "fps": 60 },
  "zoomPresets": [
    { "id": "p1", "name": "Editor", "rect": { "x": 0.1, "y": 0.1, "w": 0.5, "h": 0.5 } }
  ],
  "edits": {
    "zooms": [
      { "id": "z1", "startUs": 4100000, "endUs": 8200000,
        "rect": { "x": 0.1, "y": 0.1, "w": 0.5, "h": 0.5 },
        "easeInUs": 400000, "easeOutUs": 400000, "easing": "easeInOutCubic",
        "origin": "live" }
    ],
    "cuts": [ { "id": "c1", "startUs": 20000000, "endUs": 23500000 } ],
    "cursor": { "hidden": false },
    "clicks": { "effect": "none" }
  }
}
```

- `origin` on a zoom is `"live"` (triggered while recording), `"auto"` (suggested), `"manual"` or `"ai"` (M2).
- Zoom rects keep the output aspect ratio. Cuts are in source time; the timeline maps to output time.
- Unknown fields must be preserved on save, so an older build never destroys newer data.
- Optional `edits.drawings` (live drawing, 2026-11-19): `{ "strokes": [{ "id", "startUs", "endUs", "tool",
  "color", "width", "points", "text"?, "origin" }], "liveImported": true }`. Strokes are vectors in source
  pixels with appear and disappear times; they are never burned into `screen.mp4`. Details in
  `2026-11-19-live-drawing-design.md`.
- Optional `edits.checklist` (AI checklist, 2026-11-19): `{ "items": [{ "id", "text", "atUs" (null while open),
  "by"? ("auto", "ai", "hand", "transcript", "editor") }], "liveImported": true }`. Imported from the `checklist`
  lines the first time the take opens. Details in `2026-11-19-ai-checklist-design.md`.
- Optional `edits.keys` (keypress log, 2026-11-19): `{ "show": true, "position": "bottomLeft", "size": "M", "style": "ink",
  "items": [{ "id", "startUs", "endUs", "keys": ["Ctrl", "S"], "count", "hidden" }], "liveImported": true }`. Imported from the
  `key` lines the first time the take opens; unknown values read as the defaults and are kept. Details in
  `2026-11-19-keypress-overlay-design.md`.

## Technical calls (Claude's, open to correction)

1. **One renderer for preview and export.** The compositor draws a frame for any time `t`. Preview
   plays it live; export steps it frame by frame. The webview encodes the frames (WebCodecs
   `VideoEncoder`, hardware first, falling back to no preference); FFmpeg only muxes the audio and
   writes the MP4. (Changed 2026-11-17, approved by Mauricio: the first plan piped raw pixels to
   FFmpeg for encoding.) The product spec's "FFmpeg pipeline" for compositing is dropped because two
   renderers would drift.
2. **Compositor starts on Canvas 2D / WebGL2 behind an interface, WebGPU later.** M1 only needs
   crop + scale + cursor; a simpler backend is testable everywhere. The interface keeps the WebGPU
   swap cheap when layouts and masks arrive.
3. **Screen capture via the `windows-capture` crate** (wraps WGC) instead of raw bindings.
   To verify on Windows first: frame timestamps, cursor exclusion, and excluding our own windows
   from capture (`SetWindowDisplayAffinity` / `WDA_EXCLUDEFROMCAPTURE`).
4. **Mic via the `wasapi` crate**, written straight to WAV.
5. **Recording encode via an FFmpeg sidecar process**, fragmented MP4 without B-frames, hardware
   encoder probed at startup with `libx264` fallback. Minimum FFmpeg 5.1.
6. **Monorepo with pnpm workspaces:** `apps/desktop` (Tauri + React), `packages/*` (format,
   timeline, compositor, …), `crates/capture` (Rust).

Calls 3–5 were unverified until tried on the Windows machine; the first local session spiked them
before anything was built on top.

**Spiked 2026-11-16: calls 3 to 5 hold** on Windows (60 fps CFR at 1080p, mic drift about 1 ms over
3 min, own window and cursor excluded). Two required changes and the numbers: `docs/spikes/2026-11-16-capture-spike.md`.

## M1 build order

1. `packages/format` + sample project generator.
2. Editor shell: load project, synced playback, timeline with zoom + cut blocks, inspector.
3. Zoom editing on canvas + auto zoom from clicks. Undo/redo, autosave.
4. (Windows) Capture spike → capture engine writing valid `project.marz`.
5. (Windows) Tauri shell: Home, recorder mini toolbar, hotkeys, zoom presets.
6. (Windows) Export.

Steps 1–3 and 4 can run in parallel.

## Left to the builder

Component structure, state shape, test layout, exact easing curves, timeline visuals (pending the
separate visual design pass in the product spec, section 14).

- 2026-12-15: optional `edits.audio.typing` (boolean, default true when missing). Quiet typing: the cleaned
  mic copy `cache/mic.clean.wav` is turned down by 30 dB between sentences (transcript words padded 250 ms
  before and 400 ms after; gaps under 0.5 s kept), so keyboard clicks drop out. No transcript means no gate.
  `mic.wav` is never touched; preview and export read the copy when `denoise` or `typing` is on.
