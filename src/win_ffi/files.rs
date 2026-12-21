//! Explorer, the clipboard and the Recycle Bin.

use super::*;

pub fn reveal_in_explorer(file_path: &str) -> bool {
    let p = Path::new(file_path);
    let v_p = verbatim_path(p);
    let plain = file_path
        .strip_prefix(r"\\?\UNC\")
        .map(|s| format!(r"\\{s}"))
        .or_else(|| file_path.strip_prefix(r"\\?\").map(str::to_owned))
        .unwrap_or_else(|| file_path.to_owned());
    if v_p.exists() {
        let wide = to_wide_null(&plain);
        let shell_ok = unsafe {
            let hr_com = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let mut pidl = std::ptr::null_mut();
            let mut ok = false;
            if SHParseDisplayName(PCWSTR(wide.as_ptr()), None, &mut pidl, 0, None).is_ok()
                && !pidl.is_null()
            {
                ok = SHOpenFolderAndSelectItems(pidl, None, 0).is_ok();
                ILFree(Some(pidl));
            }
            if hr_com.is_ok() {
                CoUninitialize();
            }
            ok
        };
        if shell_ok {
            return true;
        }
        let arg = format!("/select,\"{plain}\"");
        Command::new("explorer.exe").raw_arg_compat(&arg).spawn().is_ok()
    } else if let Some(parent) = p.parent() {
        let v_parent = verbatim_path(parent);
        if v_parent.exists() {
            let plain_parent = Path::new(&plain)
                .parent()
                .map(|pp| pp.to_string_lossy().into_owned())
                .unwrap_or(plain);
            Command::new("explorer.exe").arg(plain_parent).spawn().is_ok()
        } else {
            false
        }
    } else {
        false
    }
}

pub(super) trait CommandRawExt {
    fn raw_arg_compat(&mut self, raw: &str) -> &mut Self;
}

impl CommandRawExt for Command {
    fn raw_arg_compat(&mut self, raw: &str) -> &mut Self {
        use std::os::windows::process::CommandExt;
        self.raw_arg(raw)
    }
}

/// Opens a file with its usual app, like double-clicking it.
pub fn open_file(file_path: &str) -> bool {
    let wide = to_wide_null(file_path);
    let hr = unsafe {
        windows::Win32::UI::Shell::ShellExecuteW(
            HWND::default(),
            windows::core::w!("open"),
            PCWSTR(wide.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL,
        )
    };
    // A handle above 32 means the shell took the file.
    (hr.0 as isize) > 32
}

pub fn copy_file_to_clipboard(file_path: &str) -> bool {
    if !Path::new(file_path).exists() {
        return false;
    }
    let mut wide_path = to_wide_null(file_path);
    wide_path.push(0);

    let header_size = std::mem::size_of::<DROPFILES>();
    let total_bytes = header_size + wide_path.len() * 2;
    let df = DROPFILES {
        pFiles: header_size as u32,
        pt: POINT { x: 0, y: 0 },
        fNC: FALSE,
        fWide: TRUE,
    };

    unsafe {
        if OpenClipboard(HWND::default()).is_err() {
            return false;
        }
        let _ = EmptyClipboard();
        let Ok(hmem) = GlobalAlloc(GMEM_MOVEABLE, total_bytes) else {
            let _ = CloseClipboard();
            return false;
        };
        let ptr = GlobalLock(hmem) as *mut u8;
        if ptr.is_null() {
            let _ = windows::Win32::Foundation::GlobalFree(hmem);
            let _ = CloseClipboard();
            return false;
        }
        std::ptr::copy_nonoverlapping(&df as *const DROPFILES as *const u8, ptr, header_size);
        std::ptr::copy_nonoverlapping(
            wide_path.as_ptr() as *const u8,
            ptr.add(header_size),
            wide_path.len() * 2,
        );
        let _ = GlobalUnlock(hmem);
        let ok = SetClipboardData(15, HANDLE(hmem.0)).is_ok();
        if !ok {
            let _ = windows::Win32::Foundation::GlobalFree(hmem);
        }
        let _ = CloseClipboard();
        ok
    }
}

pub fn hide_path(path: &Path) {
    let vpath = verbatim_path(path);
    let wide: Vec<u16> = vpath
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    unsafe {
        let attrs = GetFileAttributesW(PCWSTR(wide.as_ptr()));
        if attrs != INVALID_FILE_ATTRIBUTES && (attrs & FILE_ATTRIBUTE_HIDDEN.0) == 0 {
            let _ = SetFileAttributesW(
                PCWSTR(wide.as_ptr()),
                FILE_FLAGS_AND_ATTRIBUTES(attrs | FILE_ATTRIBUTE_HIDDEN.0),
            );
        }
    }
}

pub fn move_to_recycle_bin(path: &Path) -> Result<(), String> {
    if !path.exists() {
        return Ok(());
    }
    let abs = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .map(|cwd| cwd.join(path))
            .unwrap_or_else(|_| path.to_path_buf())
    };
    let raw = abs.to_string_lossy();
    let unc_fixed;
    let clean = if let Some(rest) = raw.strip_prefix(r"\\?\UNC\") {
        unc_fixed = format!(r"\\{rest}");
        unc_fixed.as_str()
    } else {
        raw.strip_prefix(r"\\?\").unwrap_or(&raw)
    };
    let wide: Vec<u16> = std::ffi::OsStr::new(clean)
        .encode_wide()
        .chain(std::iter::once(0))
        .chain(std::iter::once(0))
        .collect();
    let mut op = SHFILEOPSTRUCTW {
        hwnd: HWND::default(),
        wFunc: FO_DELETE,
        pFrom: PCWSTR(wide.as_ptr()),
        pTo: PCWSTR::null(),
        fFlags: (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_SILENT | FOF_NOERRORUI).0 as u16,
        fAnyOperationsAborted: FALSE,
        hNameMappings: std::ptr::null_mut(),
        lpszProgressTitle: PCWSTR::null(),
    };
    let rc = unsafe { SHFileOperationW(&mut op) };
    if rc == 0 && !op.fAnyOperationsAborted.as_bool() && !path.exists() {
        return Ok(());
    }
    Err(format!("Failed to move {} to Recycle Bin (rc={rc})", path.display()))
}
