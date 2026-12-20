//! Makes sure the recorder is running, and that it is the same version.

use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

use windows::core::w;
use windows::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ACCESS_DENIED};
use windows::Win32::System::Threading::{OpenMutexW, SYNCHRONIZATION_SYNCHRONIZE};

use super::{send_request, DaemonSnapshot, IpcRequest};

/// Whether a recorder runs, even if it does not answer yet.
pub fn is_recorder_running() -> bool {
    unsafe {
        match OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, false, w!("Local\\RewarpCaptureDaemonSingleton")) {
            Ok(held) => CloseHandle(held).is_ok(),
            // It runs with more rights than we do.
            Err(_) => GetLastError() == ERROR_ACCESS_DENIED,
        }
    }
}

fn snapshot() -> Option<DaemonSnapshot> {
    send_request(&IpcRequest::GetSnapshot).ok()?.snapshot
}

/// Starts the recorder if there is none, and one of another version anew,
/// unless that is recording. Can take seconds.
pub fn ensure_daemon_running() {
    let recorder = std::env::current_exe().ok().map(|me| me.with_file_name(super::RECORDER_EXE)).filter(|p| p.exists());
    let Some(recorder) = recorder else { return };
    if let Some(running) = snapshot() {
        let busy = running.recording_active || (running.config.replay_on && running.ring_buffer_bytes > 0);
        if busy || running.daemon_version == env!("CARGO_PKG_VERSION") {
            return;
        }
        let _ = send_request(&IpcRequest::ShutdownDaemon);
        wait_until(Duration::from_secs(3), || !is_recorder_running());
    }
    if is_recorder_running() {
        // It is only just starting.
        wait_until(Duration::from_secs(15), || snapshot().is_some());
        return;
    }
    // The scheduled task starts it with admin rights and no question; started
    // directly, it has to ask for them.
    let by_task = crate::win_ffi::run_startup_task(&recorder);
    if !by_task {
        start(&recorder);
    }
    if !wait_until(Duration::from_secs(6), || snapshot().is_some()) && by_task && !is_recorder_running() {
        // Accepted, but nothing happened (on battery, for one).
        start(&recorder);
        wait_until(Duration::from_secs(9), || snapshot().is_some());
    }
}

fn start(recorder: &Path) {
    if let Err(e) = Command::new(recorder).spawn() {
        crate::log::error("ipc", &format!("the recorder could not be started: {e}"));
    }
}

fn wait_until(at_most: Duration, done: impl Fn() -> bool) -> bool {
    let end = Instant::now() + at_most;
    while Instant::now() < end {
        if done() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    false
}
