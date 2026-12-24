// Fails when vitest would run test files from .claude/ (agent worktrees hold full copies of the repo).
// `pnpm test` runs this first; see docs/LEARNINGS.md (2026-12-24).
import { spawnSync } from "node:child_process";
import { fileURLToPath } from "node:url";

const root = fileURLToPath(new URL("..", import.meta.url));
const run = spawnSync("pnpm exec vitest list --filesOnly", {
  cwd: root,
  encoding: "utf8",
  shell: true,
  maxBuffer: 64 * 1024 * 1024,
});
if (run.status !== 0) {
  console.error(`vitest list failed (exit ${run.status})\n${run.stderr}`);
  process.exit(1);
}
const files = run.stdout.split(/\r?\n/).map((l) => l.trim()).filter(Boolean);
const bad = files.filter((f) => /(^|[\\/])\.claude[\\/]/.test(f));
if (bad.length > 0) {
  console.error(`vitest would run ${bad.length} test file(s) from .claude/ (agent worktrees). Exclude "**/.claude/**" in vitest.config.ts.`);
  for (const f of bad.slice(0, 5)) console.error(`  ${f}`);
  process.exit(1);
}
console.log(`test scope ok: ${files.length} test files, none under .claude/`);
