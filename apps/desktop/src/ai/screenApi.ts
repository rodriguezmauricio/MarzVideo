import { invoke } from "@tauri-apps/api/core";
import type { ScreenScan } from "@marz/autoedit";

/** Desktop only: the screen scan of the project's screen track (numbers only, cached in the project's
 * `cache` folder by Rust). Times are moved onto the project's source clock with the track's offset. */
export async function scanScreen(dir: string, file: string, offsetUs: number): Promise<ScreenScan> {
  const scan = await invoke<ScreenScan>("screen_scan", { projectDir: dir, screenFile: file });
  return { ...scan, samples: scan.samples.map((s) => ({ ...s, tUs: s.tUs + offsetUs })) };
}
