# Record more: plan

Design: `docs/superpowers/specs/2026-11-30-record-more-design.md`. Branch `claude/record-more-de8f1a`, not merged.

1. Format: `parts` schema and helpers in `packages/format/src/parts.ts` (part at a time, part starts, merge of
   events and transcripts with shifted times and `pN-` word ids). Tests.
2. Timeline: `importPartLive` in `packages/timeline/src/parts.ts` (live layouts, drawings, cursor, keys, checklist per
   part, `pN-` ids). Tests.
3. Rust join: `crates/capture/src/parts.rs` (adopt, times, joined screen, camera, mic, system, stamp, project.json
   update) and the CLI `marz-parts join <folder>` for the sample. Unit tests on the pure parts, one FFmpeg test on two
   tiny takes (length equals the sum).
4. App: `prepare_parts` command, readable part files, Record more target in the recorder (`open_recorder` with
   `appendTo`, size check, All day off, record into `parts/N.marz`, land on the parent), per-part transcription,
   export and noise removal accept `cache/joined/`, archive refuses Remove raw files with parts.
5. Editor: Record more button (R) in the header, reload on the same folder, playhead to the new part, AI pass scoped
   to the new part, part markers on the timeline, DESIGN-SYSTEM.md entries.
6. Sample: `pnpm sample:parts` writes `samples/demo-parts.marz` (two parts). Browser check at 1440 x 900 and
   1280 x 720.
7. Windows app: record, stop, Record more, stop; ffprobe length of the export equals the sum, frame grabs across the
   join, audio in sync.
8. Docs: M1 format section, CLAUDE.md status, LEARNINGS.
