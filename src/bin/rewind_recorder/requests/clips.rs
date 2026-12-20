//! The clips folder as a whole: which one, what is in it, importing, and
//! going back to a backup.

use super::*;

/// Looks for files that came or went, at most every 10 s. Call it on a thread
/// that has time.
pub(in super::super) fn sync_library(core: &Core) {
    let folder = {
        let Ok(mut g) = core.lock() else { return };
        if g.library_synced_at.is_some_and(|t| t.elapsed() < Duration::from_secs(10)) {
            return;
        }
        g.library_synced_at = Some(Instant::now());
        PathBuf::from(&g.config.clips_folder)
    };
    match sync(&folder) {
        Ok(()) => {
            let _ = core.lock().map(|mut g| g.clips_dirty = true);
        }
        Err(e) => rewind::log::warn("library", &format!("sync failed: {e}")),
    }
}

/// Takes a while with many new clips, so never under the core lock.
pub(super) fn sync(folder: &Path) -> Result<(), String> {
    ClipLibrary::open_own()?.sync_folder(folder)
}

pub(super) fn set_folder(core: &Core, path: String) -> Answer {
    if !Path::new(&path).is_dir() {
        return Err("Clips folder does not exist".to_owned());
    }
    {
        let mut g = lock(core)?;
        g.config.clips_folder.clone_from(&path);
        let _ = g.config.save_to_dir(&AppConfig::app_data_dir());
    }
    let _ = sync(Path::new(&path));
    let mut g = lock(core)?;
    g.clips_dirty = true;
    done(&mut g, "Clips folder updated".to_owned())
}

pub(super) fn import(core: &Core, folders: Vec<String>, move_files: bool) -> Answer {
    let root = PathBuf::from(&lock(core)?.config.clips_folder);
    let folders: Vec<PathBuf> = folders.into_iter().map(PathBuf::from).collect();
    let (imported, skipped) = import_external_clips(&folders, &root, move_files)?;
    let synced = sync(&root);
    let mut g = lock(core)?;
    g.clips_dirty = true;
    let message = if let Err(e) = synced {
        rewind::log::warn("daemon", &format!("import sync failed: {e}"));
        format!("Imported {imported} clip(s) — library refresh failed, see log")
    } else if skipped > 0 {
        format!("Imported {imported} clip(s) ({skipped} already present)")
    } else {
        format!("Imported {imported} clip(s) into Rewind")
    };
    done(&mut g, message)
}

pub(super) fn restore(core: &Core, file: &Path, real_folders: bool) -> Answer {
    let backup = rewind::backup::read_backup(file)?;
    // A backup sits inside its clips folder: that one is used if the current
    // one is different, as after a new installation.
    let root = match rewind::backup::clips_root_of(file) {
        Some(root) => root,
        None => PathBuf::from(&lock(core)?.config.clips_folder),
    };
    let _ = sync(&root);
    let mut g = lock(core)?;
    g.config.clips_folder = root.to_string_lossy().into_owned();
    let (restored, missing) = rewind::backup::apply_backup(&g.library, &backup, &root)?;
    rewind::backup::merge_config(&mut g.config, &backup);
    g.config.real_files = real_folders;
    if real_folders {
        g.file_into_real_folders();
    }
    for clip in g.library.list_active_clips().unwrap_or_default() {
        g.tag(clip.id);
    }
    let _ = g.config.save_to_dir(&AppConfig::app_data_dir());
    g.clips_dirty = true;
    let message = if missing > 0 {
        format!("Restored {restored} clips ({missing} from the backup were not found)")
    } else {
        format!("Restored {restored} clips")
    };
    done(&mut g, message)
}
