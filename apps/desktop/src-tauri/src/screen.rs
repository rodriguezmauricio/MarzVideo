//! The screen scan for the AI pass: which parts of the screen changed and when, as numbers only
//! (see `marz_export::scan`). The result is cached in the project's `cache` folder.

use crate::projects::{Allowed, checked};
use marz_export::scan::Scan;
use tauri::State;

/// Scan the project's screen track (or its proxy). `screen_file` is the file name from the
/// project's `tracks.screen.file`, never a path.
#[tauri::command(async)]
pub fn screen_scan(allowed: State<'_, Allowed>, project_dir: String, screen_file: String) -> Result<Scan, String> {
    let dir = checked(&allowed, &project_dir)?;
    if screen_file.is_empty() || screen_file.contains(['/', '\\']) || screen_file.contains("..") {
        return Err(format!("unexpected screen file {screen_file}"));
    }
    let ffmpeg = marz_export::tools::find_ffmpeg().map_err(|_| "FFmpeg is missing".to_string())?;
    marz_export::scan::ensure_scan(&ffmpeg, &dir, &screen_file)
}
