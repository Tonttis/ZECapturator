//! Our own window: maximized, full screen, its place.

use super::*;

pub(super) struct ThreadWndSearch {
    pub(super) best: isize,
    pub(super) best_area: i64,
}

pub(super) unsafe extern "system" fn enum_thread_wnd_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
    use windows::Win32::UI::WindowsAndMessaging::{
        GetWindow, GetWindowLongW, GetWindowTextW, IsWindowVisible, GWL_EXSTYLE, GW_OWNER,
        WS_EX_TOOLWINDOW,
    };
    if !IsWindowVisible(hwnd).as_bool() {
        return TRUE;
    }
    if GetWindow(hwnd, GW_OWNER).is_ok() {
        return TRUE;
    }
    if ((GetWindowLongW(hwnd, GWL_EXSTYLE) as u32) & WS_EX_TOOLWINDOW.0) != 0 {
        return TRUE;
    }
    let state = &mut *(lparam.0 as *mut ThreadWndSearch);
    let mut buf = [0_u16; 64];
    let len = GetWindowTextW(hwnd, &mut buf);
    if len > 0 && String::from_utf16_lossy(&buf[..len as usize]) == "ZECapturator" {
        state.best = hwnd.0 as isize;
        return FALSE;
    }
    let mut cr = RECT::default();
    let area = if GetClientRect(hwnd, &mut cr).is_ok() {
        (cr.right - cr.left).max(0) as i64 * (cr.bottom - cr.top).max(0) as i64
    } else {
        0
    };
    if state.best == 0 || area > state.best_area {
        state.best = hwnd.0 as isize;
        state.best_area = area;
    }
    TRUE
}

pub(super) fn find_own_main_hwnd() -> Option<HWND> {
    use windows::Win32::System::Threading::GetCurrentThreadId;
    use windows::Win32::UI::WindowsAndMessaging::EnumThreadWindows;

    unsafe {
        let mut search = ThreadWndSearch {
            best: 0,
            best_area: -1,
        };
        let _ = EnumThreadWindows(
            GetCurrentThreadId(),
            Some(enum_thread_wnd_cb),
            LPARAM(&mut search as *mut ThreadWndSearch as isize),
        );
        if search.best != 0 {
            Some(HWND(search.best as *mut _))
        } else {
            None
        }
    }
}

pub fn apply_win11_rounded_corners_to_active_window() -> bool {
    unsafe {
        let Some(hwnd) = find_own_main_hwnd() else {
            return false;
        };
        // Windows' own short animation when minimizing, maximizing and
        // restoring. The new size is drawn right away (see `sync_window`).
        let off: u32 = 0;
        DwmSetWindowAttribute(hwnd.0 as isize, 3, &off, 4);
        frame_like_a_window(hwnd, true)
    }
}

/// Windows 11 gives a window round corners and a thin edge. In fullscreen they
/// would let through what is behind.
unsafe fn frame_like_a_window(hwnd: HWND, on: bool) -> bool {
    const CORNERS: u32 = 33;
    const EDGE_COLOUR: u32 = 34;
    // Round or square; the usual colour or none.
    let (corners, edge): (u32, u32) = if on { (2, 0xFFFF_FFFF) } else { (1, 0xFFFF_FFFE) };
    DwmSetWindowAttribute(hwnd.0 as isize, EDGE_COLOUR, &edge, 4);
    DwmSetWindowAttribute(hwnd.0 as isize, CORNERS, &corners, 4) == 0
}

/// Brings this program's window to the front.
pub fn bring_own_window_to_front() {
    if let Some(hwnd) = find_own_main_hwnd() {
        unsafe {
            let _ = windows::Win32::UI::WindowsAndMessaging::SetForegroundWindow(hwnd);
        }
    }
}

/// Where the window was before fullscreen: its outer rect, and for a
/// maximized window also the size it goes back to when restored.
#[derive(Clone, Copy)]
pub(super) struct BeforeFullscreen {
    pub(super) rect: RECT,
    pub(super) maximized: Option<WINDOWPLACEMENT>,
}
pub(super) static SAVED_FS_RECT: Mutex<Option<BeforeFullscreen>> = Mutex::new(None);

/// Scripted checks run off-screen: fullscreen then stays at this position
/// instead of covering the monitor somebody is using.
pub static FULLSCREEN_AT: std::sync::OnceLock<(i32, i32)> = std::sync::OnceLock::new();

/// Adds or removes the maximized flag without the jump (and one frame at the
/// old size) that restoring the window would show.
pub(super) unsafe fn set_maximized_flag(hwnd: HWND, on: bool) {
    let style = GetWindowLongPtrW(hwnd, GWL_STYLE);
    let flag = WS_MAXIMIZE.0 as isize;
    SetWindowLongPtrW(hwnd, GWL_STYLE, if on { style | flag } else { style & !flag });
}

/// Fills the screen with the window, or puts it back. Right away: Windows' own
/// animation stretches a picture of the old size and flickers when the new one
/// arrives.
pub fn set_own_window_maximized(on: bool) {
    use windows::Win32::UI::WindowsAndMessaging::{ShowWindow, SWP_NOMOVE, SWP_NOZORDER, SW_MAXIMIZE, SW_RESTORE};
    unsafe {
        let Some(hwnd) = find_own_main_hwnd() else { return };
        if FULLSCREEN_AT.get().is_some() {
            // Scripted run: stay off-screen and only take the size.
            let (w, h) = if on { (1920, 1032) } else { (1280, 800) };
            let _ = SetWindowPos(hwnd, HWND_TOP, 0, 0, w, h, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
            return;
        }
        let _ = ShowWindow(hwnd, if on { SW_MAXIMIZE } else { SW_RESTORE });
    }
}

pub fn own_window_rect() -> Option<(i32, i32, i32, i32)> {
    unsafe {
        let hwnd = find_own_main_hwnd()?;
        if IsIconic(hwnd).as_bool() {
            return None;
        }
        let mut rc = RECT::default();
        if GetWindowRect(hwnd, &mut rc).is_ok() {
            Some((rc.left, rc.top, rc.right - rc.left, rc.bottom - rc.top))
        } else {
            None
        }
    }
}

/// Top-left corner of the window's content on the desktop, in pixels.
pub fn own_client_origin() -> Option<(i32, i32)> {
    unsafe {
        let hwnd = find_own_main_hwnd()?;
        let mut p = windows::Win32::Foundation::POINT::default();
        windows::Win32::Graphics::Gdi::ClientToScreen(hwnd, &mut p).as_bool().then_some((p.x, p.y))
    }
}

pub fn own_client_size() -> Option<(i32, i32)> {
    unsafe {
        let hwnd = find_own_main_hwnd()?;
        if IsIconic(hwnd).as_bool() {
            return None;
        }
        let mut rc = RECT::default();
        if GetClientRect(hwnd, &mut rc).is_ok() {
            Some((rc.right - rc.left, rc.bottom - rc.top))
        } else {
            None
        }
    }
}

pub(super) static SAVED_FS_PAD: std::sync::Mutex<(i32, i32, i32, i32)> = std::sync::Mutex::new((0, 0, 0, 0));

pub fn fullscreen_pad_px() -> (i32, i32, i32, i32) {
    SAVED_FS_PAD.lock().map(|g| *g).unwrap_or((0, 0, 0, 0))
}

pub fn set_active_window_borderless_fullscreen(fullscreen: bool) -> bool {
    let marker = crate::config::AppConfig::app_data_dir().join(".fullscreen_active");
    if fullscreen {
        let _ = std::fs::write(&marker, b"1");
    } else {
        let _ = std::fs::remove_file(&marker);
        if let Ok(mut p) = SAVED_FS_PAD.lock() {
            *p = (0, 0, 0, 0);
        }
    }
    unsafe {
        let Some(hwnd) = find_own_main_hwnd() else {
            return false;
        };
        frame_like_a_window(hwnd, !fullscreen);
        if fullscreen {
            if let Ok(mut guard) = SAVED_FS_RECT.lock() {
                if guard.is_none() {
                    let mut rect = RECT::default();
                    if GetWindowRect(hwnd, &mut rect).is_ok() {
                        let mut place = WINDOWPLACEMENT { length: std::mem::size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
                        let maximized = (IsZoomed(hwnd).as_bool() && GetWindowPlacement(hwnd, &mut place).is_ok()).then_some(place);
                        if maximized.is_some() {
                            set_maximized_flag(hwnd, false);
                        }
                        *guard = Some(BeforeFullscreen { rect, maximized });
                    }
                }
            }
            let Some(mut rc) = monitor_rect(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST)) else {
                return false;
            };
            if let Some(&(x, y)) = FULLSCREEN_AT.get() {
                rc = RECT { left: x, top: y, right: x + rc.right - rc.left, bottom: y + rc.bottom - rc.top };
            }
            let cx = rc.left + (rc.right - rc.left) / 2;
            let cy = rc.top + (rc.bottom - rc.top) / 2;
            let has_mon = |x: i32, y: i32| -> bool {
                !windows::Win32::Graphics::Gdi::MonitorFromPoint(
                    windows::Win32::Foundation::POINT { x, y },
                    windows::Win32::Graphics::Gdi::MONITOR_DEFAULTTONULL,
                )
                .0
                .is_null()
            };
            // Extend 1px beyond an unshared monitor edge so OpenGL ICDs (AMD/NVIDIA)
            // do not promote the borderless window into Direct Flip DWM-bypass,
            // which drops WGC/DWM window captures (Discord stream) to 0 fps.
            let (pl, pt, pr, pb) = if !has_mon(cx, rc.bottom + 1) {
                (0, 0, 0, 1)
            } else if !has_mon(cx, rc.top - 1) {
                (0, 1, 0, 0)
            } else if !has_mon(rc.right + 1, cy) {
                (0, 0, 1, 0)
            } else if !has_mon(rc.left - 1, cy) {
                (1, 0, 0, 0)
            } else {
                (0, 0, 0, 1)
            };
            if let Ok(mut p) = SAVED_FS_PAD.lock() {
                *p = (pl, pt, pr, pb);
            }
            let quiet = if FULLSCREEN_AT.get().is_some() { SWP_NOACTIVATE } else { SET_WINDOW_POS_FLAGS(0) };
            SetWindowPos(
                hwnd,
                HWND_TOP,
                rc.left - pl,
                rc.top - pt,
                (rc.right - rc.left) + pl + pr,
                (rc.bottom - rc.top) + pt + pb,
                SWP_FRAMECHANGED | SWP_NOOWNERZORDER | SWP_SHOWWINDOW | quiet,
            )
            .is_ok()
        } else {
            let saved = SAVED_FS_RECT.lock().ok().and_then(|mut g| g.take());
            if let Some(BeforeFullscreen { rect: rc, maximized }) = saved {
                if maximized.is_some() {
                    set_maximized_flag(hwnd, true);
                }
                let ok = SetWindowPos(
                    hwnd,
                    HWND_NOTOPMOST,
                    rc.left,
                    rc.top,
                    rc.right - rc.left,
                    rc.bottom - rc.top,
                    SWP_FRAMECHANGED | SWP_NOOWNERZORDER | SWP_SHOWWINDOW,
                )
                .is_ok();
                if let Some(place) = maximized {
                    // Back to the size it had before it was maximized, for "restore".
                    let _ = SetWindowPlacement(hwnd, &place);
                }
                ok
            } else {
                true
            }
        }
    }
}
