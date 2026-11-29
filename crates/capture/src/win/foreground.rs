//! The front window's program and title, for the "All day" never-record rules (`crate::privacy`),
//! plus the local time stamp and free disk space the "All day" runner needs.

use windows::Win32::Foundation::{CloseHandle, HWND};
use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::System::Threading::{OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION};
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowTextW, GetWindowThreadProcessId};
use windows::core::{HSTRING, PWSTR};

/// The window in front: its program path (empty when Windows does not say) and title.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrontWindow {
    pub exe: String,
    pub title: String,
    /// It belongs to this process (the recorder's own bars): never a reason to pause.
    pub own: bool,
}

/// The front window now, or None when there is none (desktop switching, lock screen).
pub fn front_window() -> Option<FrontWindow> {
    unsafe {
        let hwnd: HWND = GetForegroundWindow();
        if hwnd.0.is_null() {
            return None;
        }
        let mut buf = [0u16; 512];
        let n = GetWindowTextW(hwnd, &mut buf).max(0) as usize;
        let title = String::from_utf16_lossy(&buf[..n.min(buf.len())]);
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        let own = pid == std::process::id();
        let mut exe = String::new();
        if pid != 0
            && let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid)
        {
            let mut path = [0u16; 1024];
            let mut len = path.len() as u32;
            if QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(path.as_mut_ptr()), &mut len).is_ok() {
                exe = String::from_utf16_lossy(&path[..(len as usize).min(path.len())]);
            }
            let _ = CloseHandle(h);
        }
        Some(FrontWindow { exe, title, own })
    }
}

/// Local time as `YYYY-MM-DD HH.mm` (the take name stamp).
pub fn local_stamp() -> String {
    let t = unsafe { GetLocalTime() };
    format!("{:04}-{:02}-{:02} {:02}.{:02}", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute)
}

/// Bytes free for this user on the drive holding `dir`, or None when Windows cannot say.
pub fn free_bytes(dir: &std::path::Path) -> Option<u64> {
    let mut free = 0u64;
    let path = HSTRING::from(dir.as_os_str());
    unsafe { GetDiskFreeSpaceExW(&path, Some(&mut free), None, None) }.ok()?;
    Some(free)
}
