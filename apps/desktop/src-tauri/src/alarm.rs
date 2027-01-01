//! The loud stop of an "All day" (Pack 1, never lose a day). When it ends without the person
//! pressing Stop: a message on screen (Windows makes the warning sound), the same sentence kept in
//! `last-stop.json` so Home shows it until it is closed, and a line in the log.

use std::path::PathBuf;

use marz_capture::stopnote::{self, StopNote};
use tauri::{AppHandle, Manager};

/// Where the last stop is kept: the app config folder, beside `settings.json`.
fn dir(app: &AppHandle) -> Option<PathBuf> {
    app.path().app_config_dir().ok()
}

/// Record that the All day stopped by itself for `reason` after `parts` saved parts, and make noise.
pub fn loud_stop(app: &AppHandle, reason: &str, parts: usize) {
    let note = StopNote::new(&marz_capture::log::local_now(), reason, parts);
    marz_capture::log::event("stopped", &note.sentence());
    if let Some(d) = dir(app)
        && let Err(e) = stopnote::save(&d, &note)
    {
        marz_capture::log::event("warning", &format!("could not keep the stop note: {e}"));
    }
    #[cfg(windows)]
    marz_capture::win::alarm::loud_stop(&note.sentence());
}

/// The sentence of the last stop the person has not closed yet (Home shows it).
#[tauri::command(async)]
pub fn last_stop_get(app: AppHandle) -> Option<String> {
    dir(&app).and_then(|d| stopnote::unseen(&d)).map(|n| n.sentence())
}

/// The person closed the line on Home.
#[tauri::command(async)]
pub fn last_stop_dismiss(app: AppHandle) -> Result<(), String> {
    match dir(&app) {
        Some(d) => stopnote::dismiss(&d).map_err(|e| e.to_string()),
        None => Ok(()),
    }
}

/// Start the log in the app's local data folder (`...\com.marz.recorder\logs`).
pub fn start_log(app: &AppHandle) {
    if let Ok(d) = app.path().app_local_data_dir() {
        marz_capture::log::init(&d.join("logs"));
    }
}
