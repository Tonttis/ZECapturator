//! The recorder needs admin rights for hotkeys in games that have them.

use windows::core::w;

use super::*;

pub(super) fn is_process_elevated() -> bool {
    let mut token = HANDLE::default();
    let mut elevation = TOKEN_ELEVATION::default();
    let size = std::mem::size_of::<TOKEN_ELEVATION>() as u32;
    // SAFETY: room for exactly the struct that is asked for.
    unsafe {
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
            return false;
        }
        let out = std::ptr::from_mut(&mut elevation).cast();
        let known = GetTokenInformation(token, TokenElevation, Some(out), size, &mut 0).is_ok();
        let _ = CloseHandle(token);
        known && elevation.TokenIsElevated != 0
    }
}

/// Starts this program again as admin, which Windows asks the user about.
/// False when that was declined.
pub(super) fn relaunch_elevated() -> bool {
    let Ok(exe) = std::env::current_exe() else { return false };
    let exe = to_wide_null(&exe.to_string_lossy());
    let quoted = |a: String| if a.contains(' ') { format!("\"{a}\"") } else { a };
    let args = to_wide_null(&std::env::args().skip(1).map(quoted).collect::<Vec<_>>().join(" "));
    let (exe, args) = (PCWSTR(exe.as_ptr()), PCWSTR(args.as_ptr()));
    let started = unsafe { ShellExecuteW(None, w!("runas"), exe, args, PCWSTR::null(), SW_SHOWNORMAL) };
    started.0 as isize > 32
}
