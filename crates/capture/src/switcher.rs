//! Which of the recorder's own windows Alt+Tab and Win+Tab list.
//!
//! While the recorder is open the big Home window is hidden, so the recorder needs exactly one
//! entry there: the bar. The full-screen overlay stays out. Windows decides this from two
//! extended window styles, so the rule is plain bit work that can be tested anywhere.

/// `WS_EX_TOOLWINDOW`: kept out of Alt+Tab, Win+Tab and the taskbar.
pub const WS_EX_TOOLWINDOW: u32 = 0x0000_0080;
/// `WS_EX_APPWINDOW`: forced into the taskbar, Alt+Tab and Win+Tab.
pub const WS_EX_APPWINDOW: u32 = 0x0004_0000;

/// The extended style that lists the window (`true`) or keeps it out (`false`); other bits stay.
pub fn ex_style_for(ex: u32, in_switcher: bool) -> u32 {
    if in_switcher {
        (ex | WS_EX_APPWINDOW) & !WS_EX_TOOLWINDOW
    } else {
        (ex | WS_EX_TOOLWINDOW) & !WS_EX_APPWINDOW
    }
}

/// The bar is the recorder's one entry in Alt+Tab and Win+Tab, so minimizing or restoring it
/// moves the overlay with it. `Some(true)` minimizes the overlay, `Some(false)` restores it.
pub fn overlay_follows_bar(bar_minimized: bool, overlay_minimized: bool) -> Option<bool> {
    (bar_minimized != overlay_minimized).then_some(bar_minimized)
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOPMOST: u32 = 0x0000_0008;
    const NOREDIRECTIONBITMAP: u32 = 0x0020_0000;

    #[test]
    fn a_listed_window_is_an_app_window_and_not_a_tool_window() {
        let ex = ex_style_for(TOPMOST | WS_EX_TOOLWINDOW, true);
        assert_eq!(ex & WS_EX_APPWINDOW, WS_EX_APPWINDOW);
        assert_eq!(ex & WS_EX_TOOLWINDOW, 0);
    }

    #[test]
    fn a_hidden_window_is_a_tool_window_and_not_an_app_window() {
        let ex = ex_style_for(TOPMOST | WS_EX_APPWINDOW, false);
        assert_eq!(ex & WS_EX_TOOLWINDOW, WS_EX_TOOLWINDOW);
        assert_eq!(ex & WS_EX_APPWINDOW, 0);
    }

    #[test]
    fn other_style_bits_are_left_alone() {
        let keep = TOPMOST | NOREDIRECTIONBITMAP;
        assert_eq!(ex_style_for(keep | WS_EX_APPWINDOW, false) & keep, keep);
        assert_eq!(ex_style_for(keep | WS_EX_TOOLWINDOW, true) & keep, keep);
    }

    #[test]
    fn asking_twice_gives_the_same_answer() {
        for listed in [true, false] {
            let once = ex_style_for(TOPMOST, listed);
            assert_eq!(ex_style_for(once, listed), once);
        }
    }

    #[test]
    fn the_overlay_goes_down_and_up_with_the_bar() {
        assert_eq!(overlay_follows_bar(true, false), Some(true), "bar minimized: overlay follows");
        assert_eq!(overlay_follows_bar(false, true), Some(false), "bar restored: overlay comes back");
        assert_eq!(overlay_follows_bar(false, false), None, "nothing to do");
        assert_eq!(overlay_follows_bar(true, true), None, "already together");
    }
}
