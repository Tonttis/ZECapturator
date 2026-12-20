//! Disk space and files: what is free, what the clips take, what lies in a
//! folder.

use std::fs::Metadata;
use std::os::windows::fs::MetadataExt;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use super::*;

/// Free and total bytes of the drive `path` is on.
pub fn drive_space(path: &Path) -> Option<(u64, u64)> {
    use windows::core::PCWSTR;
    use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;

    let wide = crate::win_ffi::to_wide_null(&path.to_string_lossy());
    let (mut free, mut total) = (0_u64, 0_u64);
    unsafe { GetDiskFreeSpaceExW(PCWSTR(wide.as_ptr()), Some(&mut free), Some(&mut total), None) }.ok()?;
    Some((free, total))
}

pub fn free_disk_space_bytes(path: &Path) -> Option<u64> {
    drive_space(path).map(|(free, _)| free)
}

/// Every file in `dir` and below, except in hidden folders (".thumbnails")
/// and behind links, which may lead anywhere or in circles.
pub(super) fn each_file(dir: &Path, visit: &mut dyn FnMut(PathBuf, &Metadata)) {
    const IS_LINK: u32 = 0x400;
    let Ok(entries) = fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        // Comes with the listing: no extra look at the disk.
        let Ok(meta) = entry.metadata() else { continue };
        if meta.file_attributes() & IS_LINK != 0 {
            continue;
        }
        if !meta.is_dir() {
            visit(entry.path(), &meta);
        } else if !entry.file_name().to_string_lossy().starts_with('.') {
            each_file(&entry.path(), visit);
        }
    }
}

/// Removes files that were being written when Rewarp or the PC crashed. Only
/// those untouched for a while: another one may be in the works right now.
pub fn remove_unfinished_files(dir: &Path) {
    each_file(dir, &mut |file, meta| {
        let name = file.to_string_lossy().to_ascii_lowercase();
        let unfinished = [".mp4.tmp", ".mkv.tmp", ".mp4.trimtmp"].iter().any(|end| name.ends_with(end));
        let age = meta.modified().ok().and_then(|t| t.elapsed().ok());
        if unfinished && age.is_some_and(|t| t.as_secs() > 3600) {
            let _ = fs::remove_file(&file);
        }
    });
}

static USAGE: Mutex<Option<(PathBuf, Instant, u64)>> = Mutex::new(None);

/// Makes the next [`total_disk_usage_bytes`] count again.
pub fn invalidate_disk_usage_cache() {
    *USAGE.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

/// What the clips take, counted at most every 30 s.
pub fn total_disk_usage_bytes(root: &Path) -> u64 {
    let known = USAGE.lock().unwrap_or_else(|e| e.into_inner()).clone();
    if let Some((_, _, bytes)) = known.filter(|(dir, at, _)| dir == root && at.elapsed() < Duration::from_secs(30)) {
        return bytes;
    }
    let mut sum = 0;
    each_file(root, &mut |_, meta| sum += meta.len());
    *USAGE.lock().unwrap_or_else(|e| e.into_inner()) = Some((root.to_path_buf(), Instant::now(), sum));
    sum
}
