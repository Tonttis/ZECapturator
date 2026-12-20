//! Writes clips to disk and edits them without re-encoding the video. This file holds the types
//! and names shared by the parts, and picks the container; box layout, encoding and parsing
//! belong in the submodules.

mod aac;
mod edit;
mod mkv;
mod mp4_boxes;
mod mp4_mux;
mod mp4_parse;
pub(crate) mod mp4_stream;
mod mkv_read;
mod pcm;
mod sound;
mod video_nals;
#[cfg(test)]
mod fingerprint;
#[cfg(test)]
mod tests;

use std::fs;
use std::path::{Path, PathBuf};

use crate::config::{ContainerFormat, VideoCodec};
use crate::ring_buffer::EncodedPacket;

use mkv::mux_packets_to_mkv;

pub use edit::{ClipEditSpec, edit_mp4_lossless, edit_mp4_with_segments, kept_bookmarks, kept_secs};
pub(crate) use aac::AacEncoder;
pub(crate) use video_nals::{annex_b_nals, av1_sequence_header};
pub(crate) use mp4_stream::{Mp4Writer, AAC_FRAME};
pub use mp4_mux::mux_packets_to_mp4;
pub use mp4_parse::{
    Mp4Metadata, probe_mp4_audio_track_names, probe_mp4_frame_times, probe_mp4_keyframe_times, probe_mp4_metadata,
};

pub const MIX_TRACK_NAME: &str = "Rewarp Mix";

/// Also the names older versions gave it.
pub fn is_mix_track_name(name: &str) -> bool {
    ["Master Mix", "Rewind Mix", MIX_TRACK_NAME].iter().any(|n| name.eq_ignore_ascii_case(n))
}

#[derive(Debug, Clone)]
struct MuxedSample {
    offset: u64,
    size: u32,
    duration_ticks: u32,
    cts_offset: i32,
    is_sync: bool,
}

/// A file being written under a temporary name; removed again unless finished.
struct TmpFile {
    path: PathBuf,
    done: bool,
}

impl TmpFile {
    fn new(path: PathBuf) -> Self {
        Self { path, done: false }
    }

    /// Gives the file its real name; never replaces another one.
    fn finish(mut self, target: &Path) -> Result<(), String> {
        if target.exists() {
            return Err(format!("Output file already exists: {}", target.display()));
        }
        fs::rename(&self.path, target).map_err(|e| format!("rename clip: {e}"))?;
        self.done = true;
        Ok(())
    }

    /// Like `finish`, but takes the place of an older file. That one is only
    /// gone once the new one is there.
    fn replace(self, target: &Path) -> Result<(), String> {
        if !target.exists() {
            return self.finish(target);
        }
        let old = PathBuf::from(format!("{}.bak", target.display()));
        let _ = fs::remove_file(&old);
        fs::rename(target, &old).map_err(|e| format!("replace clip: {e}"))?;
        let replaced = self.finish(target);
        let _ = if replaced.is_ok() { fs::remove_file(&old) } else { fs::rename(&old, target) };
        replaced
    }
}

impl Drop for TmpFile {
    fn drop(&mut self) {
        if !self.done {
            let _ = fs::remove_file(&self.path);
        }
    }
}

/// Whether this file is an MKV, whatever it is called.
pub(crate) fn is_mkv(path: &Path) -> bool {
    fs::File::open(path).is_ok_and(|mut f| mkv_read::is_mkv(&mut f))
}

#[allow(clippy::too_many_arguments)]
pub fn mux_packets_to_file(
    path: &Path,
    packets: &[EncodedPacket],
    width: u32,
    height: u32,
    fps: u32,
    codec: VideoCodec,
    container: ContainerFormat,
    separate_audio_tracks: bool,
) -> Result<(), String> {
    let vpath = crate::win_ffi::verbatim_path(path);
    if let Some(parent) = vpath.parent() {
        fs::create_dir_all(parent).map_err(|e| {
            if e.raw_os_error() == Some(206) || path.as_os_str().len() >= 240 {
                "path too long — choose a shorter clips folder".to_owned()
            } else {
                format!("create_dir_all failed: {e}")
            }
        })?;
    }
    let res = match container {
        ContainerFormat::Mp4 => mux_packets_to_mp4(
            &vpath,
            packets,
            width,
            height,
            fps,
            codec,
            separate_audio_tracks,
        ),
        ContainerFormat::Mkv => mux_packets_to_mkv(
            &vpath,
            packets,
            width,
            height,
            fps,
            codec,
            separate_audio_tracks,
        ),
    };
    res.map_err(|e| {
        if path.as_os_str().len() >= 240 && e.contains("206") {
            "path too long — choose a shorter clips folder".to_owned()
        } else {
            e
        }
    })
}
