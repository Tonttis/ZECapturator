//! The windows for choosing a file or folder.

use super::*;

/// Shows the shell file/folder picker as a modal child of the calling thread's
/// active window, so it opens on top of (and blocks) the app instead of
/// floating free behind it. `initial_dir` is used when it names an existing
/// folder, or else its nearest existing parent.
pub(super) fn pick_path_dialog(
    pick_folder: bool,
    title_str: &str,
    // What to show: a name and patterns ("*.mp4;*.mkv").
    filter: Option<(&str, &str)>,
    initial_dir: &str,
) -> Option<String> {
    unsafe {
        let init_hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let did_init = init_hr.is_ok();

        let result = (|| -> windows::core::Result<String> {
            let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_ALL)?;
            let mut opts = dialog.GetOptions()? | FOS_FORCEFILESYSTEM;
            if pick_folder {
                opts |= FOS_PICKFOLDERS;
            }
            dialog.SetOptions(opts)?;
            if let Some((name, patterns)) = filter {
                let n1 = to_wide_null(name);
                let p1 = to_wide_null(patterns);
                let n2 = to_wide_null("All Files (*.*)");
                let p2 = to_wide_null("*.*");
                let specs = [
                    COMDLG_FILTERSPEC {
                        pszName: PCWSTR(n1.as_ptr()),
                        pszSpec: PCWSTR(p1.as_ptr()),
                    },
                    COMDLG_FILTERSPEC {
                        pszName: PCWSTR(n2.as_ptr()),
                        pszSpec: PCWSTR(p2.as_ptr()),
                    },
                ];
                let _ = dialog.SetFileTypes(&specs);
                let _ = dialog.SetFileTypeIndex(1);
            }
            let title = to_wide_null(title_str);
            dialog.SetTitle(PCWSTR(title.as_ptr()))?;
            if let Some(dir) = existing_ancestor(initial_dir) {
                let wide = to_wide_null(&dir.to_string_lossy());
                if let Ok(folder) =
                    SHCreateItemFromParsingName::<_, _, IShellItem>(PCWSTR(wide.as_ptr()), None)
                {
                    let _ = dialog.SetFolder(&folder);
                }
            }
            // Owner = this thread's active window (null when there is none, e.g. the tray daemon).
            dialog.Show(GetActiveWindow())?;
            let item = dialog.GetResult()?;
            let pwstr: PWSTR = item.GetDisplayName(SIGDN_FILESYSPATH)?;
            let path = pwstr.to_string().unwrap_or_default();
            CoTaskMemFree(Some(pwstr.0 as *const _));
            Ok(path)
        })();

        if did_init {
            CoUninitialize();
        }
        result.ok().filter(|p| !p.is_empty())
    }
}

pub(super) fn existing_ancestor(path: &str) -> Option<&Path> {
    let path = path.trim();
    if path.is_empty() {
        return None;
    }
    Path::new(path).ancestors().find(|p| p.is_dir())
}

pub fn pick_folder_dialog(initial_dir: &str) -> Option<String> {
    pick_path_dialog(true, "Select ZECapturator Clips Folder", None, initial_dir)
}

pub fn pick_export_folder_dialog() -> Option<String> {
    pick_path_dialog(true, "Export Selected Clips To Folder", None, "")
}

pub fn pick_install_folder_dialog(initial_dir: &str) -> Option<String> {
    pick_path_dialog(true, "Select ZECapturator Install Folder", None, initial_dir)
}

pub fn pick_image_file_dialog() -> Option<String> {
    pick_path_dialog(false, "Choose a picture", None, "")
}

pub fn pick_video_file_dialog() -> Option<String> {
    pick_path_dialog(false, "Choose a video", Some(("Videos", "*.mp4;*.mkv;*.mov;*.m4v;*.avi;*.wmv;*.webm")), "")
}

pub fn pick_sound_file_dialog() -> Option<String> {
    let kinds = "*.mp3;*.wav;*.m4a;*.aac;*.flac;*.wma;*.ogg;*.opus;*.mp4;*.mkv;*.mov";
    pick_path_dialog(false, "Choose music or a sound", Some(("Music and sounds", kinds)), "")
}

/// Picks a Rewarp backup file, starting in `initial_dir`.
pub fn pick_backup_file_dialog(initial_dir: &str) -> Option<String> {
    pick_path_dialog(false, "Choose a ZECapturator backup", None, initial_dir)
}

pub fn pick_exe_file_dialog() -> Option<String> {
    pick_path_dialog(false, "Select Game Executable (.exe)", Some(("Executable Files (*.exe)", "*.exe")), "")
}
