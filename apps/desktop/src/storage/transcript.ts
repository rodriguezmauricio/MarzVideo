import { mergePartTranscripts, parseTranscript, partPath, projectParts, type Project, type Transcript } from "@marz/format";
import type { ProjectStorage } from "./types";

async function readOne(storage: ProjectStorage, path: string): Promise<Transcript | null> {
  let text: string;
  try {
    text = await storage.readText(path);
  } catch {
    return null;
  }
  try {
    return parseTranscript(JSON.parse(text));
  } catch (e) {
    console.warn(`${path} is unreadable`, e);
    return null;
  }
}

/** The project's transcript, or null when there is none yet or it cannot be read. A project with parts
 *  (Record more): every part's own `transcript.json`, merged onto the project's time. */
export async function readTranscript(storage: ProjectStorage, project?: Project | null): Promise<Transcript | null> {
  const parts = project ? projectParts(project) : [];
  if (parts.length === 0) return readOne(storage, "transcript.json");
  const each = await Promise.all(parts.map((p) => readOne(storage, partPath(p, "transcript.json"))));
  return mergePartTranscripts(parts, each);
}
