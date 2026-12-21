//! The named pipe between the window and the recorder: one line of JSON there,
//! one line back. Only Rewarp's own programs are answered.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::{
    CloseHandle, LocalFree, ERROR_FILE_NOT_FOUND, ERROR_IO_PENDING, ERROR_PIPE_CONNECTED, HANDLE, HLOCAL, WAIT_OBJECT_0,
};
use windows::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows::Win32::Security::{
    GetTokenInformation, TokenUser, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER,
};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FlushFileBuffers, ReadFile, WriteFile, FILE_FLAGS_AND_ATTRIBUTES, FILE_FLAG_FIRST_PIPE_INSTANCE,
    FILE_FLAG_OVERLAPPED, FILE_GENERIC_READ, FILE_GENERIC_WRITE, FILE_SHARE_NONE, OPEN_EXISTING, PIPE_ACCESS_DUPLEX,
};
use windows::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, GetNamedPipeClientProcessId, WaitNamedPipeW,
    PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES, PIPE_WAIT,
};
use windows::Win32::System::Threading::{CreateEventW, GetCurrentProcess, OpenProcessToken, WaitForSingleObject};
use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};

use super::{IpcRequest, IpcResponse};
use crate::game_detector::program_path;
use crate::win_ffi::to_wide_null;

/// A list of 100,000 clips fits.
const LONGEST_LINE: usize = 64 * 1024 * 1024;
/// How long the other side may take to read what was sent.
const WRITE_MS: u32 = 5_000;

/// Closed when it goes out of scope.
struct Handle(HANDLE);

// SAFETY: handles may be used from any thread.
unsafe impl Send for Handle {}
unsafe impl Sync for Handle {}

impl Drop for Handle {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}

/// One end of a connection.
struct Pipe {
    pipe: Handle,
    /// Set by Windows when a read or write is done.
    done: Handle,
    /// Read, but not given out yet.
    rest: Vec<u8>,
}

/// How a read, a write or the wait for somebody to connect ended.
enum Io {
    Done(usize),
    /// Given up after the time allowed.
    Late,
    Failed,
}

impl Pipe {
    fn new(pipe: Handle) -> Option<Self> {
        let done = unsafe { CreateEventW(None, false, false, None) }.ok()?;
        Some(Self { pipe, done: Handle(done), rest: Vec::new() })
    }

    /// Opens the pipe of the recorder. It may be busy for a moment.
    fn connect(name: &str) -> Result<Self, String> {
        const WHY: &str = "The recorder is not running";
        let name = to_wide_null(name);
        let name = PCWSTR(name.as_ptr());
        let access = (FILE_GENERIC_READ | FILE_GENERIC_WRITE).0;
        for _ in 0..8 {
            let opened =
                unsafe { CreateFileW(name, access, FILE_SHARE_NONE, None, OPEN_EXISTING, FILE_FLAG_OVERLAPPED, None) };
            match opened {
                Ok(pipe) => return Self::new(Handle(pipe)).ok_or_else(|| WHY.to_owned()),
                // Not merely between two connections: there is no recorder.
                Err(e) if e.code() == ERROR_FILE_NOT_FOUND.to_hresult() && !super::is_recorder_running() => break,
                Err(_) => {}
            }
            let _ = unsafe { WaitNamedPipeW(name, 150) };
            std::thread::sleep(Duration::from_millis(30));
        }
        Err(WHY.to_owned())
    }

    /// Runs something Windows does in the background and waits for it.
    fn io(&self, at_most_ms: u32, start: impl FnOnce(*mut OVERLAPPED) -> windows::core::Result<()>) -> Io {
        let mut state = OVERLAPPED { hEvent: self.done.0, ..Default::default() };
        let mut bytes = 0;
        // SAFETY: `state` is used by Windows until the work is done or given
        // up for good; both are waited for here.
        unsafe {
            if let Err(e) = start(&mut state) {
                if e.code() == ERROR_PIPE_CONNECTED.to_hresult() {
                    return Io::Done(0);
                }
                if e.code() != ERROR_IO_PENDING.to_hresult() {
                    return Io::Failed;
                }
                if WaitForSingleObject(self.done.0, at_most_ms) != WAIT_OBJECT_0 {
                    let _ = CancelIoEx(self.pipe.0, Some(&state));
                    // It may have been done just now.
                    return match GetOverlappedResult(self.pipe.0, &state, &mut bytes, true) {
                        Ok(()) => Io::Done(bytes as usize),
                        Err(_) => Io::Late,
                    };
                }
            }
            match GetOverlappedResult(self.pipe.0, &state, &mut bytes, false) {
                Ok(()) => Io::Done(bytes as usize),
                Err(_) => Io::Failed,
            }
        }
    }

    fn write_line(&self, mut line: Vec<u8>) -> bool {
        line.push(b'\n');
        let mut left = &line[..];
        while !left.is_empty() {
            match self.io(WRITE_MS, |state| unsafe { WriteFile(self.pipe.0, Some(left), None, Some(state)) }) {
                Io::Done(n) if n > 0 => left = &left[n..],
                _ => return false,
            }
        }
        true
    }

    /// `None` when nothing (whole) came in time, or the other side is gone.
    fn read_line(&mut self, at_most: Duration) -> Option<Vec<u8>> {
        let end = Instant::now() + at_most;
        let mut chunk = vec![0; 64 * 1024];
        let mut searched = 0;
        loop {
            if let Some(at) = self.rest[searched..].iter().position(|b| *b == b'\n') {
                let rest = self.rest.split_off(searched + at + 1);
                let mut line = std::mem::replace(&mut self.rest, rest);
                line.pop();
                return Some(line);
            }
            searched = self.rest.len();
            let left = end.saturating_duration_since(Instant::now()).as_millis() as u32;
            if left == 0 || searched > LONGEST_LINE {
                return None;
            }
            match self.io(left, |state| unsafe { ReadFile(self.pipe.0, Some(&mut chunk), None, Some(state)) }) {
                Io::Done(n) if n > 0 => self.rest.extend_from_slice(&chunk[..n]),
                _ => return None,
            }
        }
    }
}

/// Asks the recorder something.
pub(super) fn ask(pipe_name: &str, request: &IpcRequest, at_most: Duration) -> Result<IpcResponse, String> {
    let request = serde_json::to_vec(request).map_err(|e| e.to_string())?;
    let mut pipe = Pipe::connect(pipe_name)?;
    if !pipe.write_line(request) {
        return Err("write ipc request failed".to_owned());
    }
    let answer = pipe.read_line(at_most).ok_or("read ipc response timed out")?;
    serde_json::from_slice(&answer).map_err(|e| format!("parse ipc response: {e}"))
}

/// Who may use the pipe: this user and Windows itself.
struct Security(PSECURITY_DESCRIPTOR);

impl Security {
    fn this_user() -> Option<Self> {
        let user = user_sid()?;
        // The elevated recorder would label the pipe High, which makes every
        // request from the window (medium) fail with access denied. A Medium
        // no-write-up label lets the window use it and still keeps programs
        // with fewer rights from writing.
        let rules = to_wide_null(&format!("D:(A;;GA;;;SY)(A;;GA;;;{user})S:(ML;;NW;;;ME)"));
        let mut made = PSECURITY_DESCRIPTOR::default();
        let rules = PCWSTR(rules.as_ptr());
        unsafe { ConvertStringSecurityDescriptorToSecurityDescriptorW(rules, SDDL_REVISION_1, &mut made, None) }.ok()?;
        Some(Self(made))
    }

    fn attributes(&self) -> SECURITY_ATTRIBUTES {
        SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: self.0 .0,
            bInheritHandle: false.into(),
        }
    }
}

impl Drop for Security {
    fn drop(&mut self) {
        let _ = unsafe { LocalFree(HLOCAL(self.0 .0)) };
    }
}

/// The id of the user this program runs as, like "S-1-5-21-...".
fn user_sid() -> Option<String> {
    // SAFETY: the buffer is as long as Windows asked for, and aligned for the
    // struct at its start.
    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).ok()?;
        let token = Handle(token);
        let mut len = 0;
        let _ = GetTokenInformation(token.0, TokenUser, None, 0, &mut len);
        let mut info = vec![0_u64; (len as usize).div_ceil(8)];
        GetTokenInformation(token.0, TokenUser, Some(info.as_mut_ptr().cast()), len, &mut len).ok()?;
        let user = info.first().map(|first| &*std::ptr::from_ref(first).cast::<TOKEN_USER>())?;
        let mut text = PWSTR::null();
        ConvertSidToStringSidW(user.User.Sid, &mut text).ok()?;
        let sid = text.to_string().ok();
        let _ = LocalFree(HLOCAL(text.0.cast()));
        sid
    }
}

/// Whether the program at the other end is one of ours: from our own folder,
/// or an installer, which runs from wherever it was downloaded to.
fn is_trusted(pipe: &Handle) -> bool {
    // Both generations of the program names, lower case, so an update that is
    // still on the older name keeps working beside the new one.
    const INSTALLED: [&str; 6] = [
        "rewarp.exe",
        "rewarp-recorder.exe",
        "rewarp-uninstall.exe",
        "zecapturator.exe",
        "zecapturator-recorder.exe",
        "zecapturator-uninstall.exe",
    ];
    let mut pid = 0;
    if unsafe { GetNamedPipeClientProcessId(pipe.0, &mut pid) }.is_err() {
        return false;
    }
    let Some(program) = program_path(pid) else { return false };
    let Some(name) = program.file_name().map(|n| n.to_string_lossy().to_ascii_lowercase()) else { return false };
    let folder_of = |p: &Path| -> Option<PathBuf> { std::fs::canonicalize(p.parent()?).ok() };
    let from_our_folder = || {
        let ours = std::env::current_exe().ok().and_then(|me| folder_of(&me));
        ours.is_some() && ours == folder_of(&program)
    };
    is_installer(&name) || (INSTALLED.contains(&name.as_str()) && from_our_folder())
}

/// Browsers add " (1)" to a second download and the updater adds the version,
/// so only the start of the name counts.
fn is_installer(name: &str) -> bool {
    (name.starts_with("rewarp-setup") || name.starts_with("zecapturator-setup")) && name.ends_with(".exe")
}

fn listen(name: &str, security: &Security, first: bool) -> Option<Pipe> {
    let name = to_wide_null(name);
    // The first one fails if another program has taken the name.
    let alone = if first { FILE_FLAG_FIRST_PIPE_INSTANCE } else { FILE_FLAGS_AND_ATTRIBUTES(0) };
    let pipe = unsafe {
        CreateNamedPipeW(
            PCWSTR(name.as_ptr()),
            PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED | alone,
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            PIPE_UNLIMITED_INSTANCES,
            256 * 1024,
            64 * 1024,
            0,
            Some(&security.attributes()),
        )
    };
    if pipe.is_invalid() { None } else { Pipe::new(Handle(pipe)) }
}

/// Answers requests until `stop`, each connection on a thread of its own.
pub fn run_pipe_server(name: &str, stop: &AtomicBool, answer: impl Fn(IpcRequest) -> IpcResponse + Sync) {
    const MOST_AT_ONCE: usize = 8;
    let Some(security) = Security::this_user() else { return };
    let connected = AtomicUsize::new(0);
    let mut first = true;
    std::thread::scope(|scope| {
        while !stop.load(Ordering::Acquire) {
            let Some(pipe) = listen(name, &security, first) else {
                std::thread::sleep(Duration::from_millis(50));
                continue;
            };
            first = false;
            let somebody = loop {
                match pipe.io(100, |state| unsafe { ConnectNamedPipe(pipe.pipe.0, Some(state)) }) {
                    Io::Late if !stop.load(Ordering::Acquire) => {}
                    Io::Done(_) => break true,
                    _ => break false,
                }
            };
            if !somebody || connected.load(Ordering::Acquire) >= MOST_AT_ONCE {
                let _ = unsafe { DisconnectNamedPipe(pipe.pipe.0) };
                std::thread::sleep(Duration::from_millis(10));
                continue;
            }
            connected.fetch_add(1, Ordering::AcqRel);
            let (answer, connected) = (&answer, &connected);
            scope.spawn(move || {
                // Counted down also when an answer panics.
                let _left = OnDrop(|| {
                    connected.fetch_sub(1, Ordering::AcqRel);
                });
                serve(pipe, answer);
            });
        }
    });
}

struct OnDrop<F: Fn()>(F);

impl<F: Fn()> Drop for OnDrop<F> {
    fn drop(&mut self) {
        (self.0)();
    }
}

fn serve(mut pipe: Pipe, answer: &impl Fn(IpcRequest) -> IpcResponse) {
    if is_trusted(&pipe.pipe) {
        while let Some(line) = pipe.read_line(Duration::from_secs(5)) {
            let response = match serde_json::from_slice(&line) {
                Ok(request) => answer(request),
                Err(e) => IpcResponse::err(format!("Invalid IPC JSON: {e}")),
            };
            let Ok(response) = serde_json::to_vec(&response) else { break };
            if !pipe.write_line(response) {
                break;
            }
        }
    }
    unsafe {
        let _ = FlushFileBuffers(pipe.pipe.0);
        let _ = DisconnectNamedPipe(pipe.pipe.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_name_an_installer_may_have_is_answered() {
        for name in [
            "rewarp-setup.exe",
            "rewarp-setup-x64.exe",
            "rewarp-setup-x64 (1).exe",
            "rewarp-setup-2.1.0-4711.exe",
            "zecapturator-setup.exe",
            "zecapturator-setup-x64.exe",
            "zecapturator-setup-2.6.0-4711.exe",
        ] {
            assert!(is_installer(name), "{name}");
        }
        assert!(!is_installer("rewarp.exe"));
        assert!(!is_installer("other-rewarp-setup.exe"));
    }

    /// Both ends in this program; `is_trusted` would refuse it, so lines are
    /// passed directly.
    #[test]
    fn long_lines_and_silence() {
        let name = format!(r"\\.\pipe\RewarpTest{}", std::process::id());
        let security = Security::this_user().unwrap();
        let mut server = listen(&name, &security, true).unwrap();
        assert!(listen(&name, &security, true).is_none(), "the name is taken");
        std::thread::scope(|scope| {
            scope.spawn(|| {
                let mut client = Pipe::connect(&name).unwrap();
                // Far more than fits into the pipe at once.
                assert!(client.write_line(vec![b'x'; 5_000_000]));
                assert!(client.write_line(b"second".to_vec()));
                assert_eq!(client.read_line(Duration::from_secs(5)).unwrap(), b"answer");
            });
            assert!(matches!(server.io(5_000, |s| unsafe { ConnectNamedPipe(server.pipe.0, Some(s)) }), Io::Done(_)));
            assert_eq!(server.read_line(Duration::from_secs(5)).unwrap().len(), 5_000_000);
            assert_eq!(server.read_line(Duration::from_secs(5)).unwrap(), b"second");
            assert!(server.read_line(Duration::from_millis(30)).is_none());
            assert!(server.write_line(b"answer".to_vec()));
        });
        assert!(server.read_line(Duration::from_secs(5)).is_none(), "the other side is gone");
    }

    #[test]
    fn strangers_are_not_answered() {
        let name = format!(r"\\.\pipe\RewarpTestStranger{}", std::process::id());
        let stop = AtomicBool::new(false);
        std::thread::scope(|scope| {
            scope.spawn(|| run_pipe_server(&name, &stop, |_| IpcResponse::ok("no")));
            std::thread::sleep(Duration::from_millis(100));
            assert!(ask(&name, &IpcRequest::GetSnapshot, Duration::from_secs(2)).is_err());
            stop.store(true, Ordering::Release);
        });
    }
}
