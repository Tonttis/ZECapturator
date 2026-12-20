//! Running programs.

use std::path::PathBuf;

use super::*;

/// The file name of a running program.
pub fn resolve_pid_exe_name(pid: u32) -> Option<String> {
    program_path(pid)?.file_name()?.to_str().map(str::to_owned)
}

/// The file of a running program.
pub fn program_path(pid: u32) -> Option<PathBuf> {
    let mut buf = [0_u16; 520];
    let mut len = buf.len() as u32;
    unsafe {
        let program = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let read = QueryFullProcessImageNameW(program, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len);
        let _ = CloseHandle(program);
        read.ok()?;
    }
    Some(PathBuf::from(String::from_utf16_lossy(&buf[..len as usize])))
}

/// Every running program: process id, the one that started it, file name.
pub(super) fn processes() -> Vec<(u32, u32, String)> {
    let mut all = Vec::new();
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return all };
        let mut entry =
            PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut more = Process32FirstW(snap, &mut entry).is_ok();
        while more {
            let name = entry.szExeFile.split(|&c| c == 0).next().unwrap_or_default();
            all.push((entry.th32ProcessID, entry.th32ParentProcessID, String::from_utf16_lossy(name)));
            more = Process32NextW(snap, &mut entry).is_ok();
        }
        let _ = CloseHandle(snap);
    }
    all
}

pub fn is_program_running(exe_name: &str) -> bool {
    processes().iter().any(|(_, _, name)| name.eq_ignore_ascii_case(exe_name))
}

/// For each program: its id, its name, and the topmost program of the same
/// name that started it (browsers and games split themselves into many).
pub fn build_process_tree_roots(pids: &[u32]) -> Vec<(u32, String, u32)> {
    if pids.is_empty() {
        return Vec::new();
    }
    let running: HashMap<u32, (u32, String)> =
        processes().into_iter().map(|(pid, parent, exe)| (pid, (parent, exe))).collect();
    let name = |pid: u32| running.get(&pid).map(|(_, exe)| exe.clone()).filter(|exe| !exe.is_empty());
    let root = |pid: u32, exe: &str| {
        let mut top = pid;
        // Ids are used again, so the list may even go in circles.
        for _ in 0..16 {
            let parent = running.get(&top).map_or(0, |p| p.0);
            if parent == 0 || parent == top || !running.get(&parent).is_some_and(|p| p.1.eq_ignore_ascii_case(exe)) {
                break;
            }
            top = parent;
        }
        top
    };
    pids.iter()
        .filter_map(|&pid| {
            let exe = resolve_pid_exe_name(pid).or_else(|| name(pid))?;
            let root = root(pid, &exe);
            Some((pid, exe, root))
        })
        .collect()
}
