# Studio look (editor)

Mauricio's pick, 2026-12-15: direction A "Studio" from the redesign mocks, with the review queue from
direction C as a tab of the right panel. A look of its own, not MarzOS and not Editorial Brutalism.
Why: the brutalist editor was hard to use (his words: "tem coisas que é quase impossível de usar").
Goal: a standard, calm editor that reads like the tools he already knows.

Mocks: `/mnt/project-files/marz-recorder/redesign/` in the project (a-studio.html, c-review.html, shots/).

## Where it applies

The editor (`.app`). `apps/desktop/src/styles/studio.css` loads last and overrides the Editorial
Brutalism rules inside `.app` only. Home, recorder bars and Settings keep DESIGN-SYSTEM.md until they
are redone in this look. Video output (`--brand-*`) never changes.

## Tokens (tokens.css, dark and light)

| Token | Job |
|---|---|
| `--st-ground` | page and preview ground |
| `--st-panel` | right panel, toolbar, timeline |
| `--st-raise` | cards, soft buttons, timeline blocks |
| `--st-text`, `--st-mute`, `--st-faint` | text: main, secondary, hints |
| `--st-line`, `--st-line2` | hairlines, button outlines |
| `--st-pc`, `--st-pc-bg` | computer sound (wave and row tint) |
| `--st-cut-bg`, `--st-cut-line`, `--st-cut-text` | cuts: soft red tint, edge, label |
| `--r`, `--r-sm`, `--r-pill` | the only radii (6, 4, pill) |

The accent `#D4FF3A` keeps its jobs: main action (Export, Play, Run the AI edit), zoom blocks, switches
on, playhead and the active tab underline (`--accent-on-ink` so it reads in light too).

## Rules

- Type: Familjen Grotesk 13px, sentence case, for everything people read. Martian Mono only for
  times, sizes and hotkey hints (10-11px). No uppercase labels.
- Radius only through `--r`, `--r-sm`, `--r-pill`. Still no shadows, blur, gradients or transitions.
- Right panel: dark, 380px, tabs as text with an accent underline: Edit, AI (I), Transcript (T),
  Checklist (K). Edit shows the selected block or the Project settings.
- AI tab: title, review queue (one cut at a time: what, time and length, why, Play around it,
  Keep this part / Cut it, Previous / Next), How to edit (silence means, notes, starters), Run the
  AI edit (Shift+E), AI edit settings. Keep only switches the cut off; nothing is deleted.
- Timeline: 128px label gutter, soft blocks (`--st-raise`), zooms in accent, cuts as a soft red tint
  with a red edge (no hatching), a "PC sound" row under Mic when the take has computer sound. Rows
  scroll when they do not fit.
- Top strip and toolbar: one quiet row each, soft buttons, hotkey hints in faint mono.
- Check at 1280 x 720, 1440 x 900 and 2560 x 1440 before every commit that touches the editor.
