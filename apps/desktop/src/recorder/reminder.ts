// The Hide all dot: pause and mute show on it, and while either one lasts it reminds every ten
// minutes (a muted mic in an All day is the silent half of a day of pieces).

export const REMINDER_MS = 10 * 60_000;

/** What is held back, as a sentence; null when nothing is. */
export function reminderText(paused: boolean, muted: boolean): string | null {
  if (paused && muted) return "Recording is paused and the mic is muted.";
  if (paused) return "Recording is paused.";
  if (muted) return "The mic is muted.";
  return null;
}

/** True when it is time to remind: the state began at `since` (null: nothing held back) and the last
 * reminder (null: none yet) was at least ten minutes ago. */
export function nextReminder({ since, lastReminder, now }: { since: number | null; lastReminder: number | null; now: number }): boolean {
  if (since === null) return false;
  return now - (lastReminder ?? since) >= REMINDER_MS;
}
