//! The swap chain of the screen's size (`VICTORY_SCREEN_SWAP`): where the picture lies on it.

use std::sync::{Mutex, OnceLock};

use windows::Win32::Foundation::HWND;

use super::title_window;

/// `VICTORY_SCREEN_SWAP=1` (off by default, read once; not with frame generation): while the window
/// covers its monitor the swap chain is of the monitor's size and the picture is scaled into it, so
/// the system can show our buffers as they are. A chain of another size is scaled by the desktop's
/// compositor, which shows each frame up to two refreshes after the card ended it. The size, or
/// `None`. (A minimised window keeps the last answer.)
pub(super) fn screen_swap() -> Option<(u32, u32)> {
    use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow};
    use windows::Win32::UI::WindowsAndMessaging::{GetClientRect, IsIconic};
    static ON: OnceLock<bool> = OnceLock::new();
    static LAST: Mutex<Option<(u32, u32)>> = Mutex::new(None);
    static WINDOW: OnceLock<usize> = OnceLock::new();
    if !*ON.get_or_init(|| std::env::var_os("VICTORY_SCREEN_SWAP").is_some_and(|v| v == "1") && !crate::fg::wanted()) {
        return None;
    }
    let hwnd = match WINDOW.get() {
        Some(&h) => HWND(h as *mut _),
        None => {
            let hwnd = title_window()?;
            HWND(*WINDOW.get_or_init(|| hwnd.0 as usize) as *mut _)
        }
    };
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    // SAFETY: plain queries of a window; the out pointers are live.
    unsafe {
        if IsIconic(hwnd).as_bool() {
            return *last;
        }
        let mut client = windows::Win32::Foundation::RECT::default();
        let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let known = GetClientRect(hwnd, &mut client).is_ok()
            && GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut info).as_bool();
        let m = info.rcMonitor;
        *last = (known && client.right > 0 && (client.right, client.bottom) == (m.right - m.left, m.bottom - m.top))
            .then_some((client.right as u32, client.bottom as u32));
    }
    *last
}

/// Where a picture lies on a screen: in its own shape in the middle with `VICTORY_KEEP_ASPECT=1`,
/// else all over it.
pub(super) fn fitted(picture: (u32, u32), screen: (u32, u32)) -> [u32; 4] {
    let (pw, ph, sw, sh) = (u64::from(picture.0.max(1)), u64::from(picture.1.max(1)), u64::from(screen.0), u64::from(screen.1));
    if std::env::var_os("VICTORY_KEEP_ASPECT").is_none_or(|v| v != "1") {
        return [0, 0, screen.0, screen.1];
    }
    let (w, h) = if pw * sh <= ph * sw { (sh * pw / ph, sh) } else { (sw, sw * ph / pw) };
    [((sw - w) / 2) as u32, ((sh - h) / 2) as u32, w as u32, h as u32]
}

