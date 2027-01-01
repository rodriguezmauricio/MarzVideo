// Settings > Devices: the keys that stay off in "All day". A browser's Ctrl+Shift+R (hard reload) or a
// call app's mute key must not stop a day's recording, so Stop, Pause, Mute and the zoom keys are not
// registered there unless this is on (crates/capture/src/hotkeys.rs `registered_for`).
import { useEffect, useState } from "react";
import { Toggle } from "./rows";
import type { SettingsApi } from "./settingsApi";

export const ALL_DAY_KEYS_NOTE =
  "Off by default: Ctrl+Shift+R also reloads your browser and the mute key is often a call app's. In All day, Stop is on the bar. Used from the next All day.";

export function AllDayKeysRow({ api, onError }: { api: SettingsApi; onError: (text: string) => void }) {
  const [on, setOn] = useState<boolean | null>(null);
  useEffect(() => {
    api.allDayKeys().then(setOn, (e) => onError(`Could not read the All day keys switch. ${String(e)}`));
  }, [api, onError]);
  if (on === null) return null;
  return (
    <>
      <div className="st-row">
        <span className="st-label">Stop, pause, mute and zoom keys in All day</span>
        <Toggle on={on} label={on ? "On" : "Off"} onChange={(next) => void api.setAllDayKeys(next).then(setOn, (e) => onError(`Could not save the All day keys switch. ${String(e)}`))} />
      </div>
      <p className="st-last">{ALL_DAY_KEYS_NOTE}</p>
    </>
  );
}
