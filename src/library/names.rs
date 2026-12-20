//! File and folder names of clips, and what can be read from them.

use super::*;

/// The folder in the clips folder with their pictures.
pub(super) const PICTURES: &str = ".thumbnails";

/// Whether `path` is `dir` or somewhere in it, whatever the case, the kind of
/// slash and the "\\?\" of long paths.
pub(super) fn is_inside(dir: &Path, path: &Path) -> bool {
    let plain = |p: &Path| {
        let p = p.to_string_lossy().replace('/', "\\").to_lowercase();
        let p = match p.strip_prefix(r"\\?\unc\") {
            Some(share) => format!(r"\\{share}"),
            None => p.trim_start_matches(r"\\?\").to_owned(),
        };
        p.trim_end_matches('\\').to_owned()
    };
    plain(path).strip_prefix(&plain(dir)).is_some_and(|rest| rest.is_empty() || rest.starts_with('\\'))
}

/// The game of a clip in "clips/Game/clip.mp4".
pub(super) fn infer_game_from_path(file: &Path, root: &Path) -> String {
    let mut inside = file.strip_prefix(root).unwrap_or(Path::new("")).components();
    match (inside.next(), inside.next()) {
        (Some(folder), Some(_)) => folder.as_os_str().to_string_lossy().into_owned(),
        _ => "Desktop".to_owned(),
    }
}

/// Makes the picture of a clip, unless there is one.
pub fn ensure_thumbnail(clip: &Path, picture: &Path, duration_secs: f32) {
    if picture.exists() {
        return;
    }
    if let Some(folder) = picture.parent() {
        let _ = fs::create_dir_all(folder);
        crate::win_ffi::hide_path(folder);
    }
    let _ = extract_mp4_thumbnail_jpg(clip, picture, (duration_secs * 0.15).min(0.5));
}

pub fn thumb_path_for(clips_root: &Path, video_path: &Path) -> PathBuf {
    let stem = video_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("clip");
    let mut hash: u32 = 0x811c_9dc5;
    for b in video_path.to_string_lossy().to_ascii_lowercase().as_bytes() {
        hash ^= *b as u32;
        hash = hash.wrapping_mul(0x0100_0193);
    }
    clips_root
        .join(PICTURES)
        .join(format!("{stem}_{hash:08x}_v3.jpg")) // v3: padding rows cropped
}

/// `name` without what Windows forbids in file names.
pub fn sanitize_filename(name: &str) -> String {
    let clean: String =
        name.chars().map(|c| if c.is_control() || r#"<>:"/\|?*"#.contains(c) { '_' } else { c }).collect();
    let clean = clean.trim().trim_matches('.');
    if clean.is_empty() {
        return "Rewind_Clip".to_owned();
    }
    // Names of devices, with or without an ending: "CON", "com1.txt".
    let stem = clean.split('.').next().unwrap_or("").trim().to_ascii_uppercase();
    let numbered = stem.strip_prefix("COM").or_else(|| stem.strip_prefix("LPT"));
    let device = ["CON", "PRN", "AUX", "NUL"].contains(&stem.as_str())
        || numbered.is_some_and(|n| n.len() == 1 && ('1'..='9').contains(&n.chars().next().unwrap_or('0')));
    if device { format!("{clean}_clip") } else { clean.to_owned() }
}

/// File name (without extension) for a renamed clip in real-files mode:
/// the name with spaces as hyphens, then when the clip was taken, e.g.
/// "Im-the-best_2026-12-19_14-05-33".
pub fn real_file_stem(title: &str, created_unix: i64) -> String {
    let words = sanitize_filename(title).split_whitespace().collect::<Vec<_>>().join("-");
    let words: String = words.chars().take(80).collect();
    match crate::win_ffi::local_datetime_parts(created_unix) {
        Some((y, mo, d, h, mi, s)) => format!("{words}_{y:04}-{mo:02}-{d:02}_{h:02}-{mi:02}-{s:02}"),
        None => format!("{words}_{created_unix}"),
    }
}

/// `dir/stem.ext`, or `dir/stem_2.ext`, `_3`… if another file has that name
/// (`except` is the clip's own current file, which may keep its name).
pub(super) fn unique_path(dir: &Path, stem: &str, ext: &str, except: &Path) -> PathBuf {
    let first = dir.join(format!("{stem}.{ext}"));
    let free = |p: &Path| !p.exists() || p.to_string_lossy().eq_ignore_ascii_case(&except.to_string_lossy());
    if free(&first) {
        return first;
    }
    (2..10_000)
        .map(|i| dir.join(format!("{stem}_{i}.{ext}")))
        .find(|p| free(p))
        .unwrap_or(first)
}

/// Where a clip lives on disk in real-files mode: its folder path under the
/// clips folder, or its game's folder when it is in no folder.
pub fn folder_dir(clips_root: &Path, collection: Option<&str>, game: &str) -> PathBuf {
    match collection {
        Some(path) => path
            .split('/')
            .filter(|s| !s.trim().is_empty())
            .fold(clips_root.to_path_buf(), |acc, seg| acc.join(sanitize_filename(seg))),
        None => clips_root.join(sanitize_filename(if game.trim().is_empty() { "Desktop" } else { game })),
    }
}

/// Removes `dir` and its empty parents, stopping at `clips_root` (never
/// removed) and at the first folder that still has anything in it.
pub fn remove_empty_dirs(dir: &Path, clips_root: &Path) {
    let mut cur = dir.to_path_buf();
    while cur != clips_root && cur.starts_with(clips_root) {
        if fs::remove_dir(&cur).is_err() {
            break;
        }
        match cur.parent() {
            Some(p) => cur = p.to_path_buf(),
            None => break,
        }
    }
}

/// True for names Rewind made up ("Valorant Clip", "Desktop Recording
/// 1797599276_749_2", empty...), shown as "Untitled" until renamed.
pub fn is_auto_title(title: &str, game: &str) -> bool {
    let t = title.trim();
    if t.is_empty() {
        return true;
    }
    let prefixes = [format!("{game} Clip"), format!("{game} Recording"), "Desktop Clip".to_owned(), "Desktop Recording".to_owned()];
    // Named by the file: "Valorant 2026-12-20 14-32-05".
    let dated = t.strip_prefix(game).unwrap_or(t).trim_start_matches(" Recording").trim_start();
    let like_a_date = |s: &[u8]| s.iter().zip(b"0000-00-00 00-00-00").all(|(c, want)| if *want == b'0' { c.is_ascii_digit() } else { c == want });
    let is_date = dated.len() >= 19 && like_a_date(&dated.as_bytes()[..19]);
    is_date || prefixes.iter().any(|p| {
        t.strip_prefix(p.as_str())
            .is_some_and(|rest| rest.chars().all(|c| c.is_ascii_digit() || c == '_' || c == ' ' || c == '-'))
    })
}

/// A clip whose game Rewind could not tell (imported from another app).
pub fn is_unknown_game(game: &str) -> bool {
    let g = game.trim();
    g.is_empty() || g.eq_ignore_ascii_case("Imported") || g.eq_ignore_ascii_case("Unknown")
}
