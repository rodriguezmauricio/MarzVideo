// Settings > Devices > Never record: the "All day" privacy list (src-tauri settings.rs
// `settings_never_record`, engine crates/capture/src/privacy.rs). Apps by program name, title words
// whole words; while one is the front window, All day pauses by itself.
import { useEffect, useState } from "react";
import type { NeverRecord, SettingsApi } from "./settingsApi";

/** "1Password, WhatsApp , ,whatsapp" -> ["1Password", "WhatsApp"]: trimmed, no empties, no repeats (any case). */
export function splitList(text: string): string[] {
  const out: string[] = [];
  for (const raw of text.split(",")) {
    const t = raw.trim();
    if (t && !out.some((o) => o.toLowerCase() === t.toLowerCase())) out.push(t);
  }
  return out;
}

export const joinList = (items: string[]) => items.join(", ");

export const NEVER_RECORD_NOTE =
  "All day pauses while one of these is the front window and goes on when it leaves. A window beside it can still show, so keep those apps in front or closed. Files stay on this laptop.";

function ListField({ label, value, onCommit }: { label: string; value: string[]; onCommit: (v: string[]) => void }) {
  const text = joinList(value);
  return (
    <div className="st-row">
      <span className="st-label">{label}</span>
      <input
        key={text}
        className="st-field grow"
        type="text"
        spellCheck={false}
        aria-label={label}
        defaultValue={text}
        onBlur={(e) => {
          const next = splitList(e.currentTarget.value);
          if (joinList(next) !== text) onCommit(next);
        }}
      />
    </div>
  );
}

export function NeverRecordRows({ api, onError }: { api: SettingsApi; onError: (text: string) => void }) {
  const [rules, setRules] = useState<NeverRecord | null>(null);
  useEffect(() => {
    api.neverRecord().then(setRules, (e) => onError(`Could not read the never record list. ${String(e)}`));
  }, [api, onError]);
  if (!rules) return null;
  const save = (next: NeverRecord) => api.setNeverRecord(next).then(setRules, (e) => onError(`Could not save the never record list. ${String(e)}`));
  return (
    <>
      <ListField label="Never record apps" value={rules.apps} onCommit={(apps) => void save({ ...rules, apps })} />
      <ListField label="Never record words in a window title" value={rules.words} onCommit={(words) => void save({ ...rules, words })} />
      <p className="st-last">{NEVER_RECORD_NOTE}</p>
    </>
  );
}
