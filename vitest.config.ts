import { configDefaults, defineConfig } from "vitest/config";

// The release build runs `pnpm test` from the repo root. Agent worktrees live under .claude/worktrees and hold
// full copies of the repo; without this they run too (29x the ffmpeg-heavy tests) and time out.
export default defineConfig({ test: { exclude: [...configDefaults.exclude, "**/.claude/**"] } });
