# Hide all: design

Date: 2026-11-30. His words: "When recording, I must be able to hide all the visuals in screen. They get in my
way. And not just shortcuts. Simple things to click. Don't make me think."

## What he gets

While recording, one button on the recording bar, "Hide all" (`eyeoff` icon, label, hotkey Ctrl+Shift+A in the
tooltip), or the hotkey, hides every recorder visual on his screen:

- the 3px rec border, the dimming outside the region and the "Recording this region" chip;
- the live zoom preset box and its handles;
- the checklist panel (it keeps listening and ticking, only the panel is gone);
- the recording bar itself, which shrinks to one small square "dot" in the bottom-right corner.

The dot is draggable and keeps its place for the rest of the app session. One click on the dot, or the hotkey
again, brings everything back exactly as it was. The recording never stops or pauses; every live hotkey (pause,
mute, zooms, layouts, draw, tick, hide cursor, stop) keeps working while hidden. Nothing in the video, the raw
tracks or `events.jsonl` changes: Hide all is screen-only.

"Start hidden": a switch on the setup bar's chip line, remembered with the setup (localStorage, like All day).
With it on, a recording starts with everything hidden and only the dot showing. Pressing Hide all during a
recording does not change the switch (he usually brings things back to press Stop, so "last state" would always
read "shown").

## What is where (checked in the code)

Only two recorder windows exist (`recorder.rs` `build_windows`): the overlay (whole monitor) and the bar. The
checklist panel and the draw layer are parts of the overlay page; the camera preview is setup-only (gone once
recording starts), so there is no camera window to hide while recording.

## Behaviour

- State lives in Rust `Live.ui_hidden`, sent in `RecState.uiHidden` to both windows (hotkey and button go to the
  same Rust function `toggle_hide_all`). UI only: no session call, no event line.
- Overlay hidden: renders nothing but keeps the checklist matcher mounted; sends no hit rects and no grab, so
  every click on the screen reaches the apps.
- Draw while hidden (hotkey): the draw layer and its tool strip show, the rest stays hidden; leaving draw mode
  goes back to hidden. Hide all pressed while drawing leaves draw mode first (strokes end there, as with Done).
- Bar hidden: the bar window shrinks to the dot (a 32 x 32 window), so no bar-sized transparent window is left
  taking clicks. The dot is the rec square on ink; paused it shows the `pause` icon in paper; with a warning it
  shows the `alert` icon in rec and the tooltip reads the warning. Warnings never bring everything back by
  themselves (a clashing hotkey would undo Start hidden on every take).
- Dot tooltip on hover: "Show all / Ctrl+Shift+A" (or the warning, or "Paused. Show all / Ctrl+Shift+A"). The
  window grows toward the screen's centre to fit it; the dot itself does not move.
- Press on the dot and move more than 4px: drags it. Press and release without moving: shows all.
- The dot's place: default bottom-right, 16px from the right edge, 64px from the bottom (above the taskbar). A
  dragged dot keeps its place (separate from the bar's own place) until the app closes.
- A failed recording returns the full setup bar (the state resets to idle).
- Setup keys (recorder open, not recording): the hotkey does nothing.

## Hotkey

Action `hideAll`, default Ctrl+Shift+A ("A" for all), name "Hide all", in `crates/capture/src/hotkeys.rs` ACTIONS
and `apps/desktop/src/settings/hotkeyMap.ts` (22 actions both); Windows hotkey id 22. Settings lists it with the other hotkeys; the intro does not (its list would scroll at 1280 x 720).
The keypress log already skips the recorder hotkeys, so it is never logged.

## Bar button (DESIGN-SYSTEM.md "Recorder: bar WHILE recording")

After Hide cursor, before the divider and Stop: the Draw button's frame, `eyeoff` icon 16px + "Hide all". It keeps
its label on a compact bar (it is the one he must find). Tooltip "Hide everything on screen / Ctrl+Shift+A",
right-aligned like Stop's.

## Not in scope

The editor, `packages/format`, the capture engine's recording core. Hide all on the setup bar (before recording).

## Tests

- Rust: hotkey count 22, id 22 unique, `dot_placement` default and anchored, start option parses with and without
  `hideAll`.
- TS: hotkey count 22, store keeps an old saved setup without `startHidden`, record options carry it.
- Browser (fake pages, 1440 x 900 and 1280 x 720): bar with Hide all, hidden overlay plus dot, dot paused and with
  a warning, setup chip line with Start hidden.
- Windows app: a short real take, Hide all clicked by simulated input, CDP screenshots of both webviews, the bar
  window's real size while hidden, a click at the old bar place reaching the app below, the take opens.
