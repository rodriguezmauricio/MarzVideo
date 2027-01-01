//! The loud stop. When an "All day" ends without the person pressing Stop, a Windows message box
//! (the warning icon makes Windows play its warning sound) stays on top of everything until it is closed, so the first thing seen in the
//! morning is "All day stopped at 04:25: reason". The same sentence is kept for Home
//! (`crate::stopnote`) and written to the log.

use std::thread;

use windows::core::PCWSTR;
use windows::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONWARNING, MB_OK, MB_SETFOREGROUND, MB_SYSTEMMODAL, MB_TOPMOST};

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Show `text` in a warning message box on its own thread (it waits for a click; nothing else
/// waits for it). Returns at once.
pub fn loud_stop(text: &str) {
    let text = wide(text);
    let _ = thread::Builder::new().name("marz-loud-stop".into()).spawn(move || unsafe {
        let title = wide("Marz Recorder");
        MessageBoxW(None, PCWSTR(text.as_ptr()), PCWSTR(title.as_ptr()), MB_OK | MB_ICONWARNING | MB_SYSTEMMODAL | MB_TOPMOST | MB_SETFOREGROUND);
    });
}
