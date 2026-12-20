//! Opening the window (`rewind.exe`), as fast as possible.

use std::process::{Child, Command};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use rewind::standby;

/// The window started ahead of time, and when.
static READY: Mutex<Option<(Child, Instant)>> = Mutex::new(None);

fn command() -> Option<Command> {
    let exe = std::env::current_exe().ok()?.with_file_name("rewind.exe");
    exe.exists().then(|| Command::new(exe))
}

/// Shows the window: the one that is ready, or else a new one.
pub(super) fn open() {
    if standby::wake() {
        return;
    }
    if let Some(mut c) = command() {
        if let Err(e) = c.spawn() {
            rewind::log::error("daemon", &format!("the window could not be started: {e}"));
        }
    }
}

/// The whole app ends: the window closes too, also one that only waits.
pub(super) fn quit() {
    if rewind::win_ffi::is_rewind_ui_open() {
        rewind::win_ffi::quit_window();
    } else if let Some((child, _)) = READY.lock().ok().and_then(|mut r| r.take()).as_mut() {
        let _ = child.kill();
    }
}

/// The pointer is on the tray icon: a window is probably wanted in a moment.
pub(super) fn get_ready() {
    let Ok(mut ready) = READY.lock() else { return };
    if let Some((child, since)) = ready.as_mut() {
        if since.elapsed() < Duration::from_secs(1) || matches!(child.try_wait(), Ok(None)) {
            return;
        }
    }
    if rewind::win_ffi::is_rewind_ui_open() {
        return;
    }
    *ready = command().and_then(|mut c| c.arg(standby::ARG).spawn().ok()).map(|c| (c, Instant::now()));
}
