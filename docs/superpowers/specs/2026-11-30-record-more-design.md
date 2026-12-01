# Record more: design

Date: 2026-11-30. Owner's yes: 30 Nov ("When I stop recording and the project is still open, I need a way to
continue recording and keep adding recordings if I need it. UX, Don't make me think."), including the format change.

## What he sees

- The editor header has a **Record more** button (icon `dot`, hotkey **R**). It saves, opens the recorder with
  the setup he used last, and the bar records as usual.
- On Stop the editor comes back on the **same project**, a little longer, with the playhead at the start of the new
  part. The AI pass runs on the new part only (once the earlier parts had their pass); what he already edited in the
  earlier parts stays as it is.
- A part recorded without the camera shows the screen only there (a screen-only layout block), never a black camera box.
- Record more is refused with one sentence when the raw files were removed after an archive ("Restore the raw files
  first.") or when the capture size differs from part 1.
- He can repeat it as often as he wants. The timeline shows a thin marker with "Part 2", "Part 3" where a part
  starts. Preview, captions, the transcript and both exports treat the parts as one video.
- Home shows the total length.
- If the app dies while a part records, opening the project recovers that part and adds it.

## Rules

- A part is a normal take folder inside the project: `parts/2.marz/`, `parts/3.marz/` (the capture engine writes
  `<name>.marz`; a part can even be opened on its own). Part 1 stays at the project root, so old projects open as
  before. Raw files of every part are never touched.
- The capture area of a new part must have the same size as part 1 (events and drawings are in screen pixels). A
  different size is refused at Record with one sentence. "All day" is off for a part.
- Parts are joined end to end. The join is where part N's first screen frame follows part N-1's last one.

## Format (optional, `version` stays 1)

`project.json` gains `parts` only when the project has more than one part:

```json
"parts": [
  { "dir": "", "startUs": 0, "durationUs": 183402000, "source": { "width": 1920, "height": 1080, "fps": 60 },
    "tracks": { "screen": { "file": "screen.mp4", "offsetUs": 0 }, "mic": { "file": "mic.wav", "offsetUs": 12400, ... } } },
  { "dir": "parts/2.marz", "startUs": 183389000, "durationUs": 61211000, "source": { ... },
    "tracks": { ... }, "liveImported": true }
]
```

- `dir`: the part's folder ("" is the project root). `tracks`: that part's own tracks, files relative to `dir`.
- `startUs`: where the part's time 0 lands on the project's time. Every event, transcript word and live mark of the
  part is shifted by it. `durationUs` is the part's own length.
- `liveImported`: the part's live layouts, drawings, hidden cursor, keys and checklist ticks became blocks (part 1
  uses the existing per-project flags).
- With `parts`, the top-level `durationUs` is the total, and the top-level `tracks` name the **joined copies** in
  `cache/joined/` (`screen.mp4`, `camera.mp4`, `mic.wav`, `system.wav`). They are derived like proxies: made by the
  app from the parts, safe to delete, made again on open. Every reader of `tracks` (preview, export, mic levels, noise
  removal, loudness) keeps working unchanged, and an older build still plays the whole video.
- `transcript.json` stays per part: the root one is part 1's, `parts/N.marz/transcript.json` is part N's. The editor
  merges them: word ids of part N get the prefix `pN-` (part 1 keeps its ids, so caption fixes and AI cuts stay).
- `zoomPresets` are merged; a part's live zooms are added shifted with ids `pN-<id>`.

## How the join works (Rust, `crates/capture/src/parts.rs`)

1. **Adopt**: on open (and after a Record more stop) every `parts/N.marz` not in `parts` is adopted: recovered first
   if it has a crash marker, then measured (ffprobe) and appended.
2. **Times**: part 1 screen offset o1, part N screen file length LN, offset oN. Part N's first frame lands on
   project time o1 + L1 + ... + L(N-1); so `startUs` = that minus oN.
3. **Screen**: stream copy (FFmpeg concat demuxer) when every part has the same codec setup (same extradata hash,
   size and fps); otherwise one re-encode of the whole. Offset = part 1's.
4. **Camera**: each part's piece is made once (30 fps, part 1's camera size, black where a part had no camera) and
   cached; the pieces are joined by stream copy. Offset 0.
5. **Mic and computer sound**: each part's piece is cut and padded to its exact length on the project clock
   (silence where the part had none) and joined. Offset 0. Mono 48 kHz for the mic, stereo for the computer sound.
6. A stamp (`cache/joined/stamp.json`: the parts' file sizes and times) skips the work when nothing changed.

Costs: the joined copies take about as much disk as the raw screen and camera of all parts (stream copy, seconds
per GB). Archive "Remove raw files" is not offered for a project with parts (it says so).

## Editor

- Load: in the app, `prepare_parts` runs first (adopt, join), with "Adding the new part" on the loading screen. It
  returns where the newest adopted part starts; the playhead goes there.
- Events: root `events.jsonl` plus each part's, shifted (`tUs`, a draw's `startUs`, a checklist tick's `atUs`).
- Live imports per part: run in a window of that part, ids `pN-...`, appended; checklist ticks match topics by text.
- AI pass after Record more: transcription only for parts whose transcript is missing or stale; rules and the AI
  provider only see the new part (when an earlier pass ran; else the whole video); AI edits before it stay, cuts meet
  at the join. A part recovered after a crash gets its pass when he presses Edit with AI.
- A part that cannot be read (killed before its first frame) is left out; the project still opens.
- Timeline: a 1 px rule in `faint` across the lanes at each part start with a "PART N" label (Martian Mono, 11px).
- Browser: the button shows; without the app it says "Recording needs the app." The sample `demo-parts` has two parts.
