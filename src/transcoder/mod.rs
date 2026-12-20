//! Compressing a clip to a size limit. This file holds the public API; `plan`
//! decides picture size, frame rate and bitrate, `run` does it
//! with `source` (pictures), `sound` and `crate::video_out` (encoding).

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32};
use std::sync::Arc;

use crate::config::AppConfig;
use crate::library::sanitize_filename;

mod plan;
mod run;
pub(crate) mod sound;
pub(crate) mod source;

pub use plan::preview_compress;
pub(crate) use run::Force;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompressCodec {
    /// The best choice that plays in Discord and browsers: HEVC.
    Auto,
    H264,
    Hevc,
    Av1,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CompressOptions {
    /// Size limit in MB of 1,048,576 bytes. The result is always below it.
    pub max_mb: u32,
    /// Picture height (short side of a vertical clip), 0 = automatic. Never scales up.
    pub height: u32,
    /// Frame rate, 0 = automatic. Never above the clip's own.
    pub fps: u32,
    pub codec: CompressCodec,
}

/// What [`preview_compress`] needs to know about a clip.
#[derive(Debug, Clone, Copy)]
pub struct CompressSource {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    /// Length after trimming.
    pub secs: f32,
    /// Size of the whole file.
    pub bytes: u64,
    /// Length of the whole file.
    pub full_secs: f32,
}

#[derive(Debug, Clone, Copy)]
pub struct CompressPreview {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    /// Expected size in MB of 1,048,576 bytes.
    pub mb: f64,
    pub hevc: bool,
    /// 0 poor .. 1 looks like the original.
    pub quality: f32,
}

/// Exports live outside the clips folder so `enforce_quota` never purges them.
/// Keep this path out of the clips tree: if `clips_folder` were an ancestor,
/// the quota scan would count files it can never delete.
fn exports_dir() -> PathBuf {
    AppConfig::app_data_dir().join("exports")
}

/// Where the compressed copy of a clip goes. Different options get different
/// names, so they don't replace each other.
pub fn compress_path(title: &str, clip_id: i64, o: CompressOptions) -> PathBuf {
    let mut suffix = format!("{}mb", o.max_mb);
    if o.height > 0 {
        suffix += &format!("_{}p", o.height);
    }
    if o.fps > 0 {
        suffix += &format!("_{}fps", o.fps);
    }
    suffix += match o.codec {
        CompressCodec::Auto => "",
        CompressCodec::H264 => "_h264",
        CompressCodec::Hevc => "_hevc",
        CompressCodec::Av1 => "_av1",
    };
    let dir = exports_dir();
    let _ = fs::create_dir_all(&dir);
    prune_old_exports(&dir, 8);
    let safe = sanitize_filename(title);
    let stem = if safe.is_empty() { format!("clip_{clip_id}") } else { safe };
    dir.join(format!("{stem}_{suffix}.mp4"))
}

fn prune_old_exports(dir: &Path, keep: usize) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    let mut files: Vec<(std::time::SystemTime, PathBuf)> = rd
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            if p.extension().and_then(|s| s.to_str()) != Some("mp4") {
                return None;
            }
            let m = e.metadata().ok()?.modified().ok()?;
            Some((m, p))
        })
        .collect();
    if files.len() <= keep {
        return;
    }
    files.sort_by_key(|entry| std::cmp::Reverse(entry.0));
    for (_, p) in files.into_iter().skip(keep) {
        let _ = fs::remove_file(p);
    }
}

/// Writes a copy of `src` to `out` that stays below `o.max_mb`. `trim` is in
/// seconds of the source; `stem_gains` mixes the separate sound tracks.
/// Returns the path and its size in bytes.
#[allow(clippy::too_many_arguments)]
pub fn compress(
    src: &Path,
    out: &Path,
    o: CompressOptions,
    trim: Option<(f32, f32)>,
    dur_hint: f32,
    progress: &Arc<AtomicU32>,
    cancel: &AtomicBool,
    stem_gains: Option<&[(usize, f32)]>,
) -> Result<(PathBuf, u64), String> {
    compress_with(src, out, o, trim, dur_hint, progress, cancel, stem_gains, Force::default())
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn compress_with(
    src: &Path,
    out: &Path,
    options: CompressOptions,
    trim: Option<(f32, f32)>,
    secs_hint: f32,
    progress: &Arc<AtomicU32>,
    cancel: &AtomicBool,
    stem_gains: Option<&[(usize, f32)]>,
    force: Force,
) -> Result<(PathBuf, u64), String> {
    run::Job { src, out, options, trim, secs_hint, progress, cancel, stem_gains, force }.run()
}
