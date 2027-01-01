//! List a window in Alt+Tab and Win+Tab, or keep it out (rule in `crate::switcher`).

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{GWL_EXSTYLE, GetWindowLongPtrW, SetWindowLongPtrW};

use crate::switcher::ex_style_for;

/// Put the window `hwnd` in the switchers (`true`) or take it out (`false`). Call it while the
/// window is still hidden: Windows reads the style when a window is shown.
pub fn set_in_switcher(hwnd: isize, in_switcher: bool) {
    let hwnd = HWND(hwnd as *mut core::ffi::c_void);
    unsafe {
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex_style_for(ex, in_switcher) as isize);
    }
}
