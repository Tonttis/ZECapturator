//! What installing, updating and removing Rewind does on disk and in the
//! registry. Never touches clips. No UI.

use std::fs;
use std::io;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};
use std::thread::sleep;
use std::time::Duration;

use windows::core::{Interface, PCWSTR};
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::Storage::Compression::{
    CloseDecompressor, CreateDecompressor, Decompress, COMPRESS_ALGORITHM_LZMS,
};
use windows::Win32::System::Com::{CoCreateInstance, IPersistFile, CLSCTX_INPROC_SERVER};
use windows::Win32::System::Registry::HKEY_CURRENT_USER;
use windows::Win32::UI::Shell::{IShellLinkW, ShellExecuteW, ShellLink};
use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, PostMessageW, SW_HIDE, WM_CLOSE};

use rewind::ipc::{send_request, IpcRequest};
use rewind::win_ffi::{
    is_hwnd_process_exe, reg_delete_key, reg_delete_value, reg_set_number, reg_set_string, reg_string, system_exe,
    to_wide_null, STARTUP_TASK_NAME,
};

const APP: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/rewind.exe.lzms"));
const RECORDER: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/rewind-daemon.exe.lzms"));

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
/// What Windows shows under "Installed apps".
const APP_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\Rewind";
const UNINSTALLER: &str = "Rewind-Uninstall.exe";
const PORTABLE: &str = "portable.flag";
const NO_WINDOW: u32 = 0x0800_0000;

/// Where Rewind goes, and whether it keeps everything in that folder.
#[derive(Clone)]
pub struct Target {
    pub dir: String,
    pub portable: bool,
}

impl Target {
    pub fn at(dir: &Path) -> Self {
        Self { dir: dir.to_string_lossy().into_owned(), portable: dir.join(PORTABLE).exists() }
    }

    /// Rewind is there already.
    pub fn exists(&self) -> bool {
        Path::new(&self.dir).join("rewind.exe").exists()
    }
}

fn env_dir(name: &str) -> Option<PathBuf> {
    std::env::var_os(name).map(PathBuf::from)
}

fn usual_dir() -> PathBuf {
    env_dir("LOCALAPPDATA").map_or_else(|| PathBuf::from(r"C:\Rewind"), |d| d.join("Programs").join("Rewind"))
}

fn installed() -> Option<Target> {
    let beside_us = std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf));
    let registered = reg_string(HKEY_CURRENT_USER, APP_KEY, "InstallLocation").map(PathBuf::from);
    [beside_us, registered, Some(usual_dir())].into_iter().flatten().map(|d| Target::at(&d)).find(Target::exists)
}

/// The Rewind that is installed, or the usual place for it.
pub fn find_target() -> Target {
    installed().unwrap_or_else(|| Target::at(&usual_dir()))
}

/// Installs or updates. `progress` goes from 0 to 100.
pub fn install(to: &Target, progress: &AtomicU32, open: bool) -> Result<(), String> {
    let step = |p| progress.store(p, Ordering::Release);
    let dir = to.dir.trim().trim_end_matches(['\\', '/']);
    if dir.is_empty() {
        return Err("Choose a folder first.".to_owned());
    }
    let dir = PathBuf::from(dir);
    let update = to.exists();
    step(10);
    // Both are unpacked before anything that works is replaced.
    let (app, recorder) = (unpack(APP)?, unpack(RECORDER)?);
    fs::create_dir_all(&dir).map_err(|e| format!("The folder could not be created: {e}"))?;
    step(25);
    close_rewind();
    step(45);
    let (app_exe, recorder_exe) = (dir.join("rewind.exe"), dir.join("rewind-daemon.exe"));
    replace(&app_exe, &app)?;
    step(60);
    replace(&recorder_exe, &recorder)?;
    step(75);

    let icon = dir.join("rewind.ico");
    let _ = fs::write(&icon, rewind::app_icon::ico_bytes());
    let flag = dir.join(PORTABLE);
    if to.portable {
        fs::write(&flag, b"portable\n").map_err(|e| format!("{PORTABLE} could not be written: {e}"))?;
        let _ = fs::create_dir_all(dir.join("data"));
    } else {
        let _ = fs::remove_file(&flag);
        // An update does not bring back a shortcut someone removed.
        for link in shortcuts().into_iter().filter(|l| !update || l.exists()) {
            if let Err(e) = create_shortcut(&link, &app_exe, &dir, &icon) {
                rewind::log::warn("installer", &format!("no shortcut at {}: {e}", link.display()));
            }
        }
        register(&dir, &icon);
    }
    step(95);
    let _ = Command::new(&recorder_exe).current_dir(&dir).spawn();
    if open {
        let _ = Command::new(&app_exe).current_dir(&dir).spawn();
    }
    step(100);
    Ok(())
}

/// Removes the program. Clips always stay; `keep`: so do the settings,
/// projects and backups.
pub fn uninstall(keep: bool, progress: &AtomicU32) -> Result<(), String> {
    let step = |p| progress.store(p, Ordering::Release);
    let target = installed();
    step(10);
    close_rewind();
    kill_rewind();
    step(45);
    for link in shortcuts() {
        let _ = fs::remove_file(&link);
        // Its own folder in the start menu; anything else is not empty.
        if let Some(folder) = link.parent().filter(|f| f.ends_with("Rewind")) {
            let _ = fs::remove_dir(folder);
        }
    }
    reg_delete_value(HKEY_CURRENT_USER, RUN_KEY, STARTUP_TASK_NAME);
    // May be refused without administrator rights. A task that is left behind
    // only fails to start something at the next sign-in.
    run_hidden("schtasks.exe", &["/delete", "/tn", STARTUP_TASK_NAME, "/f"]);
    step(65);
    let Some(target) = target else {
        reg_delete_key(HKEY_CURRENT_USER, APP_KEY);
        return Ok(());
    };
    let dir = PathBuf::from(&target.dir);
    if !keep {
        forget_everything(&data_dir(&target));
    }
    step(80);
    for name in ["rewind.exe", "rewind-daemon.exe"] {
        remove_patiently(&dir.join(name)).map_err(|e| format!("{name} could not be removed: {e}"))?;
    }
    reg_delete_key(HKEY_CURRENT_USER, APP_KEY);
    // This program may be in that folder itself, so a script removes the rest
    // once it has ended.
    let portable = if keep && target.portable { "" } else { PORTABLE };
    let script = format!(
        "$d='{}';Wait-Process -Id {} -ErrorAction SilentlyContinue;Start-Sleep -Milliseconds 500;\
         foreach($f in 'rewind.ico','{UNINSTALLER}','{portable}'){{if($f)\
         {{Remove-Item -LiteralPath (Join-Path $d $f) -Force -ErrorAction SilentlyContinue}}}};\
         if(-not (Get-ChildItem -LiteralPath $d -Force -ErrorAction SilentlyContinue))\
         {{Remove-Item -LiteralPath $d -Force -ErrorAction SilentlyContinue}}",
        target.dir.replace('\'', "''"),
        std::process::id(),
    );
    let _ = Command::new(system_exe(r"WindowsPowerShell\v1.0\powershell.exe"))
        .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &script])
        .current_dir(std::env::temp_dir())
        .creation_flags(NO_WINDOW)
        .spawn();
    step(100);
    Ok(())
}

/// Where that Rewind keeps its settings.
fn data_dir(of: &Target) -> PathBuf {
    if of.portable {
        return Path::new(&of.dir).join("data");
    }
    env_dir("APPDATA").unwrap_or_default().join("Rewind")
}

/// The folder with the clips of the installed Rewind, if it has been used.
pub fn clips_folder() -> Option<PathBuf> {
    let data = data_dir(&installed()?);
    let used = data.join("config.toml").exists() || data.join("config.json").exists();
    used.then(|| PathBuf::from(rewind::config::AppConfig::load_from_dir(&data).clips_folder))
}

/// Settings, projects and the list of clips, and the backups beside the clips.
fn forget_everything(data: &Path) {
    // Only a folder that is certainly Rewind's.
    if !data.join("config.toml").exists() && !data.join("config.json").exists() {
        return;
    }
    let clips = PathBuf::from(rewind::config::AppConfig::load_from_dir(data).clips_folder);
    if clips.is_absolute() {
        let _ = fs::remove_dir_all(rewind::backup::backup_dir(&clips));
    }
    // Clips kept in there, against all advice, stay.
    if !clips.starts_with(data) {
        let _ = fs::remove_dir_all(data);
    }
}

// ---------------------------------------------------------------------------
// Files

fn unpack(packed: &[u8]) -> Result<Vec<u8>, String> {
    const DAMAGED: &str = "This installer is damaged. Download it again.";
    if packed.len() < 1024 {
        return Err(DAMAGED.to_owned());
    }
    // SAFETY: plain calls with buffers of the lengths given.
    unsafe {
        let mut handle = Default::default();
        CreateDecompressor(COMPRESS_ALGORITHM_LZMS, None, &mut handle).map_err(|e| e.to_string())?;
        let mut size = 0;
        // Without room for the result it only tells the size, as an error.
        let _ = Decompress(handle, Some(packed.as_ptr().cast()), packed.len(), None, 0, Some(&mut size));
        let mut out = vec![0_u8; size];
        let done = Decompress(
            handle,
            Some(packed.as_ptr().cast()),
            packed.len(),
            Some(out.as_mut_ptr().cast()),
            out.len(),
            Some(&mut size),
        );
        let _ = CloseDecompressor(handle);
        if done.is_err() || out.is_empty() {
            return Err(DAMAGED.to_owned());
        }
        out.truncate(size);
        Ok(out)
    }
}

/// Replaces a program file; one that still runs is ended first.
fn replace(exe: &Path, with: &[u8]) -> Result<(), String> {
    if write_patiently(exe, with).is_ok() {
        return Ok(());
    }
    kill_rewind();
    let name = exe.file_name().unwrap_or_default().to_string_lossy().into_owned();
    write_patiently(exe, with).map_err(|e| format!("{name} could not be replaced: {e}"))
}

/// A virus scanner or a program that is just closing may hold the file a moment.
fn write_patiently(path: &Path, data: &[u8]) -> io::Result<()> {
    for _ in 0..4 {
        if fs::write(path, data).is_ok() {
            return Ok(());
        }
        sleep(Duration::from_millis(150));
    }
    fs::write(path, data)
}

/// A file that is gone already is fine.
fn remove_patiently(path: &Path) -> io::Result<()> {
    for _ in 0..10 {
        match fs::remove_file(path) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => sleep(Duration::from_millis(200)),
            _ => return Ok(()),
        }
    }
    fs::remove_file(path)
}

fn shortcuts() -> Vec<PathBuf> {
    let desktop = env_dir("USERPROFILE").map(|d| d.join("Desktop").join("Rewind.lnk"));
    let start = env_dir("APPDATA").map(|d| d.join(r"Microsoft\Windows\Start Menu\Programs\Rewind\Rewind.lnk"));
    desktop.into_iter().chain(start).collect()
}

fn create_shortcut(link: &Path, exe: &Path, dir: &Path, icon: &Path) -> windows::core::Result<()> {
    if let Some(folder) = link.parent() {
        let _ = fs::create_dir_all(folder);
    }
    let wide = |p: &Path| to_wide_null(&p.to_string_lossy());
    let _com = rewind::mf::Com::start();
    // SAFETY: every text lives until the end of the block.
    unsafe {
        let shortcut: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        let (exe, dir, icon, link) = (wide(exe), wide(dir), wide(icon), wide(link));
        shortcut.SetPath(PCWSTR(exe.as_ptr()))?;
        shortcut.SetWorkingDirectory(PCWSTR(dir.as_ptr()))?;
        shortcut.SetIconLocation(PCWSTR(icon.as_ptr()), 0)?;
        shortcut.cast::<IPersistFile>()?.Save(PCWSTR(link.as_ptr()), true)
    }
}

/// Puts Rewind into Windows' list of installed apps.
fn register(dir: &Path, icon: &Path) {
    let uninstaller = dir.join(UNINSTALLER);
    if let Ok(me) = std::env::current_exe() {
        if fs::canonicalize(&me).ok() != fs::canonicalize(&uninstaller).ok() {
            let _ = fs::copy(me, &uninstaller);
        }
    }
    let remove = format!("\"{}\" --uninstall", uninstaller.display());
    for (name, text) in [
        ("DisplayName", "Rewind"),
        ("DisplayVersion", env!("CARGO_PKG_VERSION")),
        ("Publisher", "reqonn"),
        ("InstallLocation", &dir.to_string_lossy()),
        ("DisplayIcon", &icon.to_string_lossy()),
        ("UninstallString", &remove),
        ("QuietUninstallString", &format!("{remove} --quiet")),
    ] {
        reg_set_string(HKEY_CURRENT_USER, APP_KEY, name, text);
    }
    for name in ["NoModify", "NoRepair"] {
        reg_set_number(HKEY_CURRENT_USER, APP_KEY, name, 1);
    }
}

// ---------------------------------------------------------------------------
// The Rewind that is running

/// Asks the recorder and the window to close, so nothing being saved is lost.
fn close_rewind() {
    match send_request(&IpcRequest::ShutdownDaemon) {
        Ok(answer) if !answer.ok => sleep(Duration::from_millis(500)),
        Ok(_) => {
            // It finishes what it is saving first: 12 s at most.
            for _ in 0..120 {
                if send_request(&IpcRequest::GetSnapshot).is_err() {
                    break;
                }
                sleep(Duration::from_millis(100));
            }
        }
        // Not running.
        Err(_) => {}
    }
    let title = to_wide_null("Rewind");
    // SAFETY: plain calls; the window is only asked to close.
    unsafe {
        if let Ok(window) = FindWindowW(None, PCWSTR(title.as_ptr())) {
            if is_hwnd_process_exe(window, "rewind.exe") {
                let _ = PostMessageW(window, WM_CLOSE, WPARAM(0), LPARAM(0));
            }
        }
    }
    sleep(Duration::from_millis(450));
}

fn kill_rewind() {
    const ARGS: [&str; 5] = ["/F", "/IM", "rewind.exe", "/IM", "rewind-daemon.exe"];
    use rewind::game_detector::is_program_running as running;
    if !running("rewind.exe") && !running("rewind-daemon.exe") {
        return;
    }
    run_hidden("taskkill.exe", &ARGS);
    sleep(Duration::from_millis(250));
    // The recorder may run as administrator; then Windows has to ask.
    if running("rewind-daemon.exe") {
        let (verb, exe) = (to_wide_null("runas"), to_wide_null(&system_exe("taskkill.exe").to_string_lossy()));
        let args = to_wide_null(&ARGS.join(" "));
        // SAFETY: the texts live until the call returns.
        unsafe {
            let (verb, exe, args) = (PCWSTR(verb.as_ptr()), PCWSTR(exe.as_ptr()), PCWSTR(args.as_ptr()));
            ShellExecuteW(None, verb, exe, args, PCWSTR::null(), SW_HIDE);
        }
        sleep(Duration::from_millis(850));
    }
}

fn run_hidden(program: &str, args: &[&str]) -> bool {
    Command::new(system_exe(program))
        .args(args)
        .creation_flags(NO_WINDOW)
        .output()
        .is_ok_and(|o| o.status.success())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shortcut_points_to_the_program() {
        let dir = std::env::temp_dir().join(format!("rewind_setup_test_{}", std::process::id()));
        let (exe, link) = (dir.join("Größe").join("rewind.exe"), dir.join("menu").join("Rewind.lnk"));
        create_shortcut(&link, &exe, &dir, &exe).unwrap();
        let bytes = fs::read(&link).unwrap();
        let name: Vec<u8> = "rewind.exe".encode_utf16().flat_map(u16::to_le_bytes).collect();
        assert!(bytes.windows(name.len()).any(|w| w == name));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn forgetting_everything_leaves_the_clips() {
        let root = std::env::temp_dir().join(format!("rewind_forget_test_{}", std::process::id()));
        let (data, clips) = (root.join("data"), root.join("clips"));
        let backups = rewind::backup::backup_dir(&clips);
        fs::create_dir_all(&data).unwrap();
        fs::create_dir_all(&backups).unwrap();
        fs::write(clips.join("a.mp4"), "clip").unwrap();
        fs::write(backups.join("b.json"), "{}").unwrap();
        // Not a folder of Rewind yet: nothing happens.
        forget_everything(&data);
        assert!(data.exists());
        let cfg = rewind::config::AppConfig { clips_folder: clips.to_string_lossy().into_owned(), ..Default::default() };
        cfg.save_to_dir(&data).unwrap();
        forget_everything(&data);
        assert!(!data.exists() && !backups.exists() && clips.join("a.mp4").exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_damaged_installer_says_so() {
        assert!(unpack(&[]).is_err());
        assert!(unpack(&[7; 5000]).is_err());
    }
}
