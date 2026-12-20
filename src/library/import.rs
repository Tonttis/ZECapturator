//! Brings in clips from other recorders, such as ShadowPlay and OBS.

use super::*;

/// Every MP4 and MKV in a folder and below.
pub(super) fn scan_media_files(root: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    each_file(root, &mut |file, _| {
        if file.extension().is_some_and(|e| e.eq_ignore_ascii_case("mp4") || e.eq_ignore_ascii_case("mkv")) {
            found.push(file);
        }
    });
    found
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ExternalClipPreview {
    pub file_name: String,
    pub target_game: String,
    pub size_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ExternalClipSource {
    pub app_name: String,
    pub folder: PathBuf,
    pub clip_count: usize,
    pub total_bytes: u64,
    #[serde(default)]
    pub clips: Vec<ExternalClipPreview>,
}

/// Folders that say nothing about the game.
const GENERIC_FOLDERS: [&str; 19] = [
    "videos", "clips", "captures", "recordings", "nvidia", "medal", "outplayed", "steelseries", "obs", "obs studio",
    "rewarp", "rewarpclips", "rewind", "rewindclips", "games", "temp", "export", "exports", "imported",
];

fn names_a_game(folder: &str) -> bool {
    let date_or_number = folder.chars().all(|c| c.is_ascii_digit() || "-_.".contains(c));
    !date_or_number && !GENERIC_FOLDERS.contains(&folder.to_ascii_lowercase().as_str())
}

/// The game of a clip from another recorder: the closest folder that can be
/// one, or else a game's name in the file name.
pub fn infer_import_game(file: &Path, src_root: &Path) -> String {
    let inside = file.strip_prefix(src_root).ok().and_then(Path::parent).unwrap_or(Path::new(""));
    let folders = inside.components().rev().map(|c| c.as_os_str()).chain(src_root.file_name());
    if let Some(game) = folders.filter_map(|f| f.to_str()).map(str::trim).find(|f| names_a_game(f)) {
        return game.to_owned();
    }
    let stem = file.file_stem().unwrap_or_default().to_string_lossy().to_ascii_lowercase();
    const KNOWN_GAMES: &[(&[&str], &str)] = &[
        (&["fortnite"], "Fortnite"),
        (&["valorant"], "Valorant"),
        (&["counter-strike 2", "counter strike 2", "cs2", "csgo"], "Counter-Strike 2"),
        (&["minecraft"], "Minecraft"),
        (&["roblox"], "Roblox"),
        (&["apex legends", "apex"], "Apex Legends"),
        (&["league of legends"], "League of Legends"),
        (&["overwatch"], "Overwatch 2"),
        (&["rocket league"], "Rocket League"),
        (&["warzone", "call of duty", "mw3", "bo6"], "Call of Duty"),
        (&["grand theft auto", "gtav", "gta v", "gta5"], "Grand Theft Auto V"),
        (&["rainbow six", "r6siege"], "Rainbow Six Siege"),
        (&["tarkov"], "Escape from Tarkov"),
        (&["marvel rivals"], "Marvel Rivals"),
        (&["deadlock"], "Deadlock"),
        (&["elden ring"], "Elden Ring"),
        (&["pubg"], "PUBG"),
        (&["rust"], "Rust"),
        (&["rob run"], "ROB RUN"),
    ];
    let known = KNOWN_GAMES.iter().find(|(words, _)| words.iter().any(|w| stem.contains(w)));
    known.map_or("Imported", |(_, game)| game).to_owned()
}

/// What could be imported from a folder; `None` when there is nothing.
pub fn inspect_clip_folder(app_name: &str, folder: &Path) -> Option<ExternalClipSource> {
    let clips: Vec<ExternalClipPreview> = scan_media_files(folder)
        .iter()
        .map(|file| ExternalClipPreview {
            file_name: file.file_name().unwrap_or_default().to_string_lossy().into_owned(),
            target_game: infer_import_game(file, folder),
            size_bytes: fs::metadata(file).map_or(0, |m| m.len()),
        })
        .collect();
    (!clips.is_empty()).then(|| ExternalClipSource {
        app_name: app_name.to_owned(),
        folder: folder.to_path_buf(),
        clip_count: clips.len(),
        total_bytes: clips.iter().map(|c| c.size_bytes).sum(),
        clips,
    })
}

fn read_shadowplay_folder() -> Option<PathBuf> {
    let key = r"Software\NVIDIA Corporation\Global\ShadowPlay\NVSPCAPS";
    let current_user = windows::Win32::System::Registry::HKEY_CURRENT_USER;
    crate::win_ffi::reg_string(current_user, key, "DefaultPathW").map(PathBuf::from)
}

/// The recording folder of every OBS profile.
fn read_obs_record_folders() -> Vec<PathBuf> {
    let profiles = std::env::var_os("APPDATA").map(|d| PathBuf::from(d).join(r"obs-studio\basic\profiles"));
    let Some(Ok(profiles)) = profiles.map(fs::read_dir) else { return Vec::new() };
    let settings = profiles.flatten().filter_map(|p| fs::read_to_string(p.path().join("basic.ini")).ok());
    let folder = |text: String| text.lines().find_map(|l| Some(l.strip_prefix("RecFilePath=")?.trim().to_owned()));
    settings.filter_map(folder).filter(|f| !f.is_empty()).map(PathBuf::from).collect()
}

/// The path of a folder to compare with others, links followed.
fn real_path(p: &Path) -> PathBuf {
    fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf())
}

/// Looks for clips of other recorders where those keep them.
pub fn scan_external_clip_sources(rewarp_clips_root: &Path) -> Vec<ExternalClipSource> {
    let mut places: Vec<(&str, PathBuf)> = Vec::new();
    if let Some(profile) = std::env::var_os("USERPROFILE") {
        let videos = PathBuf::from(profile).join("Videos");
        places.extend([
            ("Medal.tv", videos.join("Medal")),
            ("NVIDIA ShadowPlay", videos.join("NVIDIA")),
            ("SteelSeries Moments", videos.join("SteelSeries")),
            ("Outplayed", videos.join(r"Overwolf\Outplayed")),
            ("Xbox Game Bar", videos.join("Captures")),
        ]);
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        places.push(("Medal.tv", PathBuf::from(local).join(r"Medal\Clips")));
    }
    places.extend(read_shadowplay_folder().map(|p| ("NVIDIA ShadowPlay", p)));
    places.extend(read_obs_record_folders().into_iter().map(|p| ("OBS Studio", p)));

    let mut seen = HashSet::from([real_path(rewarp_clips_root)]);
    places.retain(|(_, folder)| seen.insert(real_path(folder)));
    places.iter().filter_map(|(app, folder)| inspect_clip_folder(app, folder)).collect()
}

/// Whether two files start with the same `len` bytes.
fn same_start(a: &Path, b: &Path, len: u64) -> bool {
    use std::io::Read;
    let open = |p: &Path| fs::File::open(p).map(|f| f.take(len));
    let (Ok(mut a), Ok(mut b)) = (open(a), open(b)) else { return false };
    let mut buf = (vec![0_u8; 256 * 1024], vec![0_u8; 256 * 1024]);
    let mut left = len;
    while left > 0 {
        let n = left.min(buf.0.len() as u64) as usize;
        if a.read_exact(&mut buf.0[..n]).is_err() || b.read_exact(&mut buf.1[..n]).is_err() || buf.0[..n] != buf.1[..n] {
            return false;
        }
        left -= n as u64;
    }
    true
}

/// Copies or moves clips in. One that is already here is skipped; only the
/// contents decide, since recorders reuse names. Files are compared only when
/// they are equally long. Returns how many were imported and how many not.
pub fn import_external_clips(
    sources: &[PathBuf],
    clips_root: &Path,
    move_files: bool,
) -> Result<(usize, usize), String> {
    fs::create_dir_all(clips_root).map_err(|e| format!("Failed to create clips folder: {e}"))?;
    // Clips already here, by the length of their content.
    let mut here: HashMap<u64, Vec<PathBuf>> = HashMap::new();
    for clip in scan_media_files(clips_root) {
        here.entry(crate::clip_tag::content_len(&clip)).or_default().push(clip);
    }
    let (mut imported, mut skipped, mut duplicates) = (0, 0, 0);
    for source in sources {
        if is_inside(&real_path(clips_root), &real_path(source)) {
            continue;
        }
        for file in scan_media_files(source) {
            let content = crate::clip_tag::content_len(&file);
            let same = here.entry(content).or_default();
            if content == 0 {
                skipped += 1;
            } else if same.iter().any(|clip| same_start(clip, &file, content)) {
                duplicates += 1;
            } else {
                let folder = clips_root.join(sanitize_filename(&infer_import_game(&file, source)));
                match bring_in(&file, &folder, move_files) {
                    Ok(clip) => {
                        same.push(clip);
                        imported += 1;
                    }
                    Err(e) => {
                        crate::log::warn("library", &format!("not imported: {}: {e}", file.display()));
                        skipped += 1;
                    }
                }
            }
        }
    }
    if duplicates > 0 {
        crate::log::info("library", &format!("import: {duplicates} clip(s) were here already"));
    }
    Ok((imported, skipped + duplicates))
}

/// Copies or moves a file into `folder`, under its own name if that is free.
fn bring_in(file: &Path, folder: &Path, move_it: bool) -> std::io::Result<PathBuf> {
    fs::create_dir_all(folder)?;
    let part = |p: Option<&std::ffi::OsStr>| p.unwrap_or_default().to_string_lossy().into_owned();
    let to = unique_path(folder, &part(file.file_stem()), &part(file.extension()), Path::new(""));
    if move_it && fs::rename(file, &to).is_ok() {
        return Ok(to);
    }
    // Half a copy (full disk) must not end up in the library.
    fs::copy(file, &to).inspect_err(|_| {
        let _ = fs::remove_file(&to);
    })?;
    if move_it {
        let _ = fs::remove_file(file);
    }
    Ok(to)
}
