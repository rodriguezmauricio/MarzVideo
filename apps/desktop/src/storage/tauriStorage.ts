import { convertFileSrc, invoke } from "@tauri-apps/api/core";
import type { ProjectStorage } from "./types";

/** App storage: a .marz folder on disk, read and written through the Rust commands in projects.rs.
 *  Media loads through the asset protocol. Rust only accepts folders Home listed or the dialog picked. */
export function createTauriStorage(dir: string): ProjectStorage {
  const sep = dir.includes("\\") ? "\\" : "/";
  return {
    readText: (path) => invoke<string>("read_text", { dir, path }),
    fileUrl: (path) => convertFileSrc(`${dir}${sep}${path}`),
    writeProjectJson: (text) => invoke<void>("write_project_json", { dir, text }),
    // The dialog and the copy run in Rust (background.rs): the page never hands over a source path.
    pickBackgroundImage: () => invoke<string | null>("pick_background_image", { dir }),
    // Record more (projects.rs `prepare_parts`): adopt the new part, join the parts.
    prepareParts: () => invoke<{ newPartUs: number | null; hasParts: boolean }>("prepare_parts", { dir }),
  };
}
