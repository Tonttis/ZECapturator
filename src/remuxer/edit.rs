//! Edits a clip without encoding its pictures again: trims, cuts, muted parts
//! and volumes. The source may be an MP4 or MKV, the result is always an MP4,
//! which takes the place of an old one only after it was checked.

use std::fs::{self, File};
use std::io::{BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use super::aac::{encode_aac, silent_aac_packet};
use super::mp4_boxes::{begin_mp4, build_aac_stsd, build_moov, build_pcm_sowt_stsd, ensure_video_stsd_pasp, finish_mdat, write_box, Kind, Track};
use super::mp4_parse::{probe_mp4_metadata, read_movie, Mp4Metadata, ParsedTrack};
use super::pcm::mix_pcm_layers;
use super::{is_mix_track_name, MuxedSample, TmpFile, MIX_TRACK_NAME};

#[derive(Debug, Clone, Default)]
pub struct ClipEditSpec<'a> {
    pub start_secs: f32,
    pub end_secs: f32,
    /// Parts to leave out, in seconds of the source.
    pub cut_ranges: &'a [(f32, f32)],
    /// Tracks are counted without the mix, here and below.
    pub muted_audio_tracks: &'a [usize],
    /// Track, from, to.
    pub audio_mute_ranges: &'a [(usize, f32, f32)],
    pub track_volumes: &'a [(usize, f32)],
    pub cancel: Option<&'a AtomicBool>,
}

impl ClipEditSpec<'_> {
    fn is_muted(&self, track: usize) -> bool {
        self.muted_audio_tracks.contains(&track)
    }

    fn volume(&self, track: usize) -> f32 {
        self.track_volumes.iter().find(|(t, _)| *t == track).map_or(1.0, |(_, v)| *v)
    }

    /// Whether this moment of a track is to be silent.
    fn is_silent(&self, track: usize, secs: f32) -> bool {
        self.audio_mute_ranges.iter().any(|&(t, a, b)| t == track && secs >= a.min(b) && secs < a.max(b))
    }
}

/// Seconds left of `start..end` once the cut parts are taken out.
pub fn kept_secs(start_secs: f32, end_secs: f32, cut_ranges: &[(f32, f32)]) -> f32 {
    kept_parts(start_secs, end_secs, cut_ranges).iter().map(|(a, b)| b - a).sum()
}

/// Where bookmarks (ms) end up in a file made of the source parts `kept`;
/// those in removed parts are gone.
pub fn kept_bookmarks(kept: &[(f32, f32)], marks_ms: &[u32]) -> Vec<u32> {
    let place = |ms: &u32| {
        let t = *ms as f32 / 1000.0;
        let part = kept.iter().position(|(a, b)| t >= *a && t < *b)?;
        let before: f32 = kept[..part].iter().map(|(a, b)| b - a).sum();
        Some(((before + t - kept[part].0) * 1000.0) as u32)
    };
    marks_ms.iter().filter_map(place).collect()
}

/// What is left of `start..end`. Bits shorter than 0.05 s don't count.
fn kept_parts(start: f32, end: f32, cut_ranges: &[(f32, f32)]) -> Vec<(f32, f32)> {
    const LEAST: f32 = 0.05;
    let start = start.max(0.0);
    let end = end.max(start + 0.25);
    let inside = |(a, b): &(f32, f32)| (a.min(*b).clamp(start, end), a.max(*b).clamp(start, end));
    let mut cuts: Vec<(f32, f32)> = cut_ranges.iter().map(inside).filter(|(a, b)| b - a > LEAST).collect();
    cuts.sort_by(|x, y| x.0.total_cmp(&y.0));
    cuts.push((end, end));
    let mut at = start;
    let mut kept = Vec::new();
    for (a, b) in cuts {
        if a - at > LEAST {
            kept.push((at, a));
        }
        at = at.max(b);
    }
    kept
}

/// A run of frames that goes into the new file, and its time in the source.
struct Segment {
    frames: std::ops::Range<usize>,
    start: f32,
    end: f32,
}

/// When each sample starts, in ticks, and after them when the last one ends.
fn starts(samples: &[MuxedSample]) -> Vec<u64> {
    let mut at = 0;
    let ends = samples.iter().map(|s| {
        at += u64::from(s.duration_ticks);
        at
    });
    std::iter::once(0).chain(ends).collect()
}

/// The frames to keep. Each run begins with a key frame, so it can begin a
/// little earlier than wanted, but never with a frame that is in already.
fn segments(video: &ParsedTrack, kept: &[(f32, f32)]) -> Vec<Segment> {
    let starts = starts(&video.samples);
    let timescale = video.timescale as f32;
    let mut out = Vec::new();
    let mut free = 0;
    for &(from, to) in kept {
        let wanted = (from * timescale) as u64;
        let end = (to.max(from + 0.05) * timescale) as u64;
        let keys = || (free..video.samples.len()).filter(|i| video.samples[*i].is_sync);
        let before = keys().take_while(|i| starts[*i] <= wanted).last();
        let Some(first) = before.or_else(|| keys().find(|i| starts[*i] < end)) else { continue };
        let last = (first..video.samples.len()).find(|i| starts[i + 1] >= end).map_or(video.samples.len(), |i| i + 1);
        let start = starts[first] as f32 / timescale;
        out.push(Segment { frames: first..last, start, end: start + (starts[last] - starts[first]) as f32 / timescale });
        free = last;
    }
    out
}

/// Carries samples from the source to the new file.
struct Copier<'a> {
    from: BufReader<File>,
    from_len: u64,
    /// Where `from` is.
    from_at: u64,
    to: BufWriter<File>,
    to_at: u64,
    buf: Vec<u8>,
    cancel: Option<&'a AtomicBool>,
}

impl Copier<'_> {
    fn write(&mut self, data: &[u8], like: &MuxedSample) -> Result<MuxedSample, String> {
        self.to.write_all(data).map_err(|e| format!("write mp4: {e}"))?;
        let offset = self.to_at;
        self.to_at += data.len() as u64;
        Ok(MuxedSample { offset, size: data.len() as u32, ..like.clone() })
    }

    /// `None` for a sample that is not in the file: it was cut short.
    fn copy(&mut self, sample: &MuxedSample) -> Result<Option<MuxedSample>, String> {
        if self.cancel.is_some_and(|c| c.load(Ordering::Acquire)) {
            return Err("Cancelled".to_owned());
        }
        if sample.offset.saturating_add(sample.size.into()) > self.from_len {
            return Ok(None);
        }
        let mut data = std::mem::take(&mut self.buf);
        data.resize(sample.size as usize, 0);
        let mut read = |from: &mut BufReader<File>| -> std::io::Result<()> {
            if self.from_at != sample.offset {
                from.seek(SeekFrom::Start(sample.offset))?;
            }
            from.read_exact(&mut data)
        };
        read(&mut self.from).map_err(|e| format!("read source clip: {e}"))?;
        self.from_at = sample.offset + u64::from(sample.size);
        let copied = self.write(&data, sample)?;
        self.buf = data;
        Ok(Some(copied))
    }
}

/// A track of the new file.
struct Made<'a> {
    kind: Kind<'a>,
    timescale: u32,
    stsd: Vec<u8>,
    samples: Vec<MuxedSample>,
}

impl Made<'_> {
    fn ticks(&self) -> u64 {
        self.samples.iter().map(|s| u64::from(s.duration_ticks)).sum()
    }
}

/// `src_path` may be an MP4 or an MKV with H.264, HEVC or AV1 video and AAC
/// or PCM sound; every sound track is kept. `dst_path` becomes an MP4.
pub fn edit_mp4_lossless(src_path: &Path, dst_path: &Path, spec: &ClipEditSpec<'_>) -> Result<Mp4Metadata, String> {
    edit_mp4_with_segments(src_path, dst_path, spec).map(|(meta, _)| meta)
}

/// Like [`edit_mp4_lossless`]; also returns the parts of the source (seconds)
/// the new file is made of. They start on keyframes, so a little earlier than
/// asked for.
pub fn edit_mp4_with_segments(
    src_path: &Path,
    dst_path: &Path,
    spec: &ClipEditSpec<'_>,
) -> Result<(Mp4Metadata, Vec<(f32, f32)>), String> {
    if dst_path.extension().is_some_and(|e| e.eq_ignore_ascii_case("mkv")) {
        return Err("Edited clips are saved as MP4".to_owned());
    }
    let kept = kept_parts(spec.start_secs, spec.end_secs, spec.cut_ranges);
    if kept.is_empty() {
        return Err("Nothing left in clip after cuts".to_owned());
    }
    let from = File::open(src_path).map_err(|e| format!("open source clip: {e}"))?;
    let from_len = from.metadata().map_err(|e| format!("open source clip: {e}"))?.len();
    let folder = dst_path.parent().unwrap_or(Path::new("."));
    fs::create_dir_all(folder).map_err(|e| format!("create folder: {e}"))?;
    check_space(folder, from_len)?;

    let tracks = read_movie(src_path)?.tracks;
    let video = tracks.iter().find(|t| t.is_video).ok_or("Source MP4 missing video track")?;
    let segments = segments(video, &kept);
    if segments.is_empty() {
        return Err("No video frames in selected range".to_owned());
    }

    let tmp = TmpFile::new(dst_path.with_extension("mp4.trimtmp"));
    let mut to = BufWriter::new(File::create(&tmp.path).map_err(|e| format!("create trimmed mp4: {e}"))?);
    let mdat_pos = begin_mp4(&mut to)?;
    let to_at = to.stream_position().map_err(|e| e.to_string())?;
    let from = BufReader::with_capacity(256 * 1024, from);
    let mut copier = Copier { from, from_len, from_at: 0, to, to_at, buf: Vec::new(), cancel: spec.cancel };

    let mut made = copy_tracks(&mut copier, src_path, &tracks, &segments, spec)?;
    made.retain(|t| !t.samples.is_empty());
    let only_sound = made.len() == 2;
    let finished: Vec<Track<'_>> = made
        .iter()
        .map(|t| Track {
            kind: match t.kind {
                Kind::Sound { name, on } => Kind::Sound { name, on: on || only_sound },
                video => video,
            },
            timescale: t.timescale,
            ticks: t.ticks(),
            stsd: &t.stsd,
            samples: &t.samples,
        })
        .collect();
    let mut f = copier.to;
    finish_mdat(&mut f, mdat_pos)?;
    write_box(&mut f, *b"moov", &build_moov(&finished, false)).and_then(|()| f.flush()).map_err(|e| format!("write mp4: {e}"))?;
    drop((f, copier.from));

    let meta = probe_mp4_metadata(&tmp.path).map_err(|e| format!("verify trimmed mp4: {e}"))?;
    tmp.replace(dst_path)?;
    Ok((meta, segments.iter().map(|s| (s.start, s.end)).collect()))
}

fn check_space(folder: &Path, bytes: u64) -> Result<(), String> {
    const MB: u64 = 1024 * 1024;
    let needed = bytes.saturating_add(500 * MB);
    match crate::library::free_disk_space_bytes(folder) {
        Some(free) if free < needed => {
            Err(format!("Low disk space: {} MB free, need {} MB (incl. 500 MB reserve)", free / MB, needed / MB))
        }
        _ => Ok(()),
    }
}

/// Copies every track that stays. A changed mix is made anew from the separate
/// tracks; it comes right after the pictures.
fn copy_tracks<'a>(
    copier: &mut Copier<'_>,
    src_path: &Path,
    tracks: &'a [ParsedTrack],
    segments: &[Segment],
    spec: &ClipEditSpec<'_>,
) -> Result<Vec<Made<'a>>, String> {
    let sounds: Vec<&ParsedTrack> = tracks.iter().filter(|t| !t.is_video).collect();
    let has_mix = sounds.len() >= 2 && is_mix_track_name(&sounds[0].handler_name);
    let is_changed = !spec.muted_audio_tracks.is_empty() || !spec.track_volumes.is_empty() || !spec.audio_mute_ranges.is_empty();
    // A single track is only encoded again for another volume; muting it and
    // silent parts need no encoder.
    let single_changed = sounds.len() == 1 && !spec.is_muted(0) && (spec.volume(0) - 1.0).abs() > 0.005;
    let new_mix = (has_mix && is_changed) || single_changed;
    let mut mix = if new_mix { make_mix(copier, src_path, segments, spec)? } else { None };

    let mut made = Vec::new();
    let mut nth_sound = 0_usize;
    for track in tracks {
        if track.is_video {
            let mut samples = Vec::new();
            for sample in segments.iter().flat_map(|s| &track.samples[s.frames.clone()]) {
                samples.extend(copier.copy(sample)?);
            }
            let kind = Kind::Video { width: track.width, height: track.height };
            made.push(Made { kind, timescale: track.timescale, stsd: ensure_video_stsd_pasp(&track.stsd_box), samples });
            made.extend(mix.take());
            continue;
        }
        let nth = nth_sound;
        nth_sound += 1;
        // The mix is not one of the tracks people mute; a change to it makes
        // a new one.
        let number = if has_mix { nth.checked_sub(1) } else { Some(nth) };
        if (nth == 0 && new_mix) || spec.is_muted(number.unwrap_or(0)) {
            continue;
        }
        let samples = copy_sound(copier, track, number.unwrap_or(0), segments, spec)?;
        let name = if track.handler_name.is_empty() { "Rewarp Audio" } else { &track.handler_name };
        let kind = Kind::Sound { name, on: is_mix_track_name(name) };
        made.push(Made { kind, timescale: track.timescale, stsd: track.stsd_box.clone(), samples });
    }
    Ok(made)
}

/// Copies the sound that belongs to the segments, with silence in muted parts.
fn copy_sound(
    copier: &mut Copier<'_>,
    track: &ParsedTrack,
    number: usize,
    segments: &[Segment],
    spec: &ClipEditSpec<'_>,
) -> Result<Vec<MuxedSample>, String> {
    let timescale = track.timescale as f32;
    let is_aac = track.stsd_box.windows(4).any(|w| w == b"mp4a");
    let mut silence: Option<Vec<u8>> = None;
    let starts = starts(&track.samples);
    let mut out = Vec::new();
    // Sound comes in packets that do not end where pictures do. Going by the
    // sum keeps the difference from adding up over many cuts.
    let (mut wanted, mut written) = (0_u64, 0_u64);
    for segment in segments {
        let start = (segment.start * timescale) as u64;
        wanted += ((segment.end - segment.start).max(0.0) * timescale).round() as u64;
        let end = start + wanted.saturating_sub(written);
        let first = starts[1..].partition_point(|e| *e <= start);
        let last = (starts[1..].partition_point(|e| *e < end) + 1).min(track.samples.len());
        for i in first..last {
            let sample = &track.samples[i];
            let copied = if !spec.is_silent(number, starts[i] as f32 / timescale) {
                copier.copy(sample)?
            } else {
                if silence.is_none() {
                    silence = if is_aac { silent_aac_packet() } else { Some(Vec::new()) };
                }
                let silence = silence.as_mut().ok_or("The muted part could not be silenced, so nothing was saved.")?;
                if !is_aac {
                    silence.resize(sample.size as usize, 0);
                }
                Some(copier.write(silence, sample)?)
            };
            if let Some(copied) = copied {
                written += u64::from(copied.duration_ticks);
                out.push(copied);
            }
        }
    }
    Ok(out)
}

/// Mixes the separate tracks (or the only one) as wanted. `None` when nothing
/// is left to hear.
fn make_mix(
    copier: &mut Copier<'_>,
    src_path: &Path,
    segments: &[Segment],
    spec: &ClipEditSpec<'_>,
) -> Result<Option<Made<'static>>, String> {
    let tracks = crate::player::decode_audio_tracks_for_export(src_path, spec.end_secs);
    if tracks.iter().all(|(_, pcm)| pcm.is_empty()) {
        return Err("The clip's audio could not be read, so nothing was saved.".to_owned());
    }
    let heard: Vec<(usize, f32, &[u8])> = tracks
        .iter()
        .enumerate()
        .map(|(i, (_, pcm))| (i, spec.volume(i).clamp(0.0, 2.0), &pcm[..]))
        .filter(|(i, volume, pcm)| !spec.is_muted(*i) && *volume > 0.001 && !pcm.is_empty())
        .collect();
    if heard.is_empty() {
        return Ok(None);
    }
    let mut mixed = Vec::new();
    for segment in segments {
        let frame = |secs: f32| (secs.max(0.0) * 48_000.0) as usize;
        let (start, end) = (frame(segment.start) * 4, frame(segment.end.max(segment.start)) * 4);
        let layers: Vec<Vec<u8>> = heard
            .iter()
            .filter_map(|(i, volume, pcm)| {
                let pcm = pcm.get(start..end.min(pcm.len())).filter(|p| !p.is_empty())?;
                Some(louder(pcm, *volume, |n| spec.is_silent(*i, segment.start + n as f32 / 48_000.0)))
            })
            .collect();
        let layers: Vec<&[u8]> = layers.iter().map(|l| &l[..]).collect();
        let full = mixed.len() + end - start;
        mixed.extend(mix_pcm_layers(&layers));
        mixed.resize(full, 0);
    }

    // Without an encoder, as it is.
    let (packets, stsd) = match encode_aac(&mixed, 24_000) {
        Some((packets, config)) => (packets, build_aac_stsd(&config)),
        None => (mixed.chunks(4096).map(<[u8]>::to_vec).collect(), build_pcm_sowt_stsd()),
    };
    let is_aac = stsd.windows(4).any(|w| w == b"mp4a");
    let mut samples = Vec::with_capacity(packets.len());
    for packet in &packets {
        let length = if is_aac { 1024 } else { packet.len() as u32 / 4 };
        let like = MuxedSample { offset: 0, size: 0, duration_ticks: length, cts_offset: 0, is_sync: true };
        samples.push(copier.write(packet, &like)?);
    }
    Ok(Some(Made { kind: Kind::Sound { name: MIX_TRACK_NAME, on: true }, timescale: 48_000, stsd, samples }))
}

/// Stereo sound at another volume, silent where `silent` says so for a pair
/// of samples.
fn louder(pcm: &[u8], volume: f32, silent: impl Fn(usize) -> bool) -> Vec<u8> {
    let mut out = vec![0; pcm.len()];
    for (n, (from, to)) in pcm.as_chunks::<4>().0.iter().zip(out.as_chunks_mut::<4>().0).enumerate() {
        if !silent(n) {
            let scaled = |a: u8, b: u8| ((f32::from(i16::from_le_bytes([a, b])) * volume).round() as i16).to_le_bytes();
            let (l, r) = (scaled(from[0], from[1]), scaled(from[2], from[3]));
            *to = [l[0], l[1], r[0], r[1]];
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cuts_leave_the_rest() {
        assert_eq!(kept_parts(1.0, 9.0, &[]), [(1.0, 9.0)]);
        assert_eq!(kept_parts(0.0, 10.0, &[(4.0, 2.0), (3.0, 5.0), (8.0, 20.0)]), [(0.0, 2.0), (5.0, 8.0)]);
        assert_eq!(kept_parts(0.0, 10.0, &[(3.0, 3.04)]), [(0.0, 10.0)], "too short to matter");
        assert!(kept_parts(2.0, 4.0, &[(0.0, 9.0)]).is_empty());
        assert_eq!(kept_secs(0.0, 10.0, &[(2.0, 5.0)]), 7.0);
    }
}
