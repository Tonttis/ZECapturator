//! Reads the index of an MP4 (`moov`): tracks, sample tables, and what can be
//! told from them. Writes nothing, and trusts no size or offset in the file.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use super::mkv_read::{is_mkv, MkvHead};
use super::mp4_boxes::box_bytes;
use super::MuxedSample;

/// What a clip file holds.
#[derive(Debug, Clone)]
pub struct Mp4Metadata {
    pub duration_secs: f32,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub codec: String,
    pub track_count: usize,
}

pub(super) struct Movie {
    timescale: u32,
    duration: u64,
    pub(super) tracks: Vec<ParsedTrack>,
}

pub(super) struct ParsedTrack {
    pub(super) is_video: bool,
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) timescale: u32,
    /// Length according to the track's head; 0 when it does not say.
    pub(super) mdhd_duration: u64,
    pub(super) stsd_box: Vec<u8>,
    pub(super) codec_label: String,
    pub(super) handler_name: String,
    pub(super) samples: Vec<MuxedSample>,
}

impl ParsedTrack {
    fn secs(&self, ticks: u64) -> f64 {
        ticks as f64 / f64::from(self.timescale.max(1))
    }

    /// When each sample is shown, and the sample, in the order of the file.
    fn shown(&self) -> impl Iterator<Item = (f64, &MuxedSample)> {
        let mut at = 0_i64;
        self.samples.iter().map(move |s| {
            let shown = at.saturating_add(i64::from(s.cts_offset));
            at = at.saturating_add(i64::from(s.duration_ticks));
            (shown as f64 / f64::from(self.timescale.max(1)), s)
        })
    }
}

fn number<const N: usize>(b: &[u8], at: usize) -> Option<[u8; N]> {
    b.get(at..at.checked_add(N)?)?.try_into().ok()
}

/// 0 past the end, here and below.
fn be_u16(b: &[u8], at: usize) -> u16 {
    number(b, at).map_or(0, u16::from_be_bytes)
}

pub(super) fn be_u32(b: &[u8], at: usize) -> u32 {
    number(b, at).map_or(0, u32::from_be_bytes)
}

fn be_u64(b: &[u8], at: usize) -> u64 {
    number(b, at).map_or(0, u64::from_be_bytes)
}

/// The boxes in `data` and what is in them, up to the first broken one.
pub(super) fn iter_boxes(data: &[u8]) -> Vec<([u8; 4], &[u8])> {
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(tag) = number(data, at + 4) {
        let (head, size) = match be_u32(data, at) {
            0 => (8, data.len() - at),
            1 => (16, be_u64(data, at + 8) as usize),
            size => (8, size as usize),
        };
        let Some(body) = at.checked_add(size).filter(|_| size >= head).and_then(|end| data.get(at + head..end)) else { break };
        out.push((tag, body));
        at += size;
    }
    out
}

/// What is in the first box called `tag`.
fn child<'a>(data: &'a [u8], tag: &[u8; 4]) -> Option<&'a [u8]> {
    iter_boxes(data).into_iter().find(|(t, _)| t == tag).map(|(_, body)| body)
}

/// The index of an MP4 or MKV.
pub(super) fn read_movie(path: &Path) -> Result<Movie, String> {
    let mut file = File::open(path).map_err(|e| format!("open mp4: {e}"))?;
    if is_mkv(&mut file) {
        return Ok(Movie { timescale: 1, duration: 0, tracks: MkvHead::read(&mut file)?.tracks(&mut file)? });
    }
    let moov = read_moov(&mut file)?;
    let (timescale, duration) = child(&moov, b"mvhd").map_or((1000, 0), timescale_and_length);
    let tracks: Vec<ParsedTrack> =
        iter_boxes(&moov).into_iter().filter(|(tag, _)| tag == b"trak").filter_map(|(_, body)| parse_trak(body)).collect();
    if tracks.is_empty() {
        return Err("No valid tracks in MP4".to_owned());
    }
    Ok(Movie { timescale, duration, tracks })
}

/// Finds the `moov` box and reads it.
fn read_moov(file: &mut File) -> Result<Vec<u8>, String> {
    const MOST: u64 = 64 * 1024 * 1024;
    let failed = |e: std::io::Error| format!("read mp4: {e}");
    let file_len = file.metadata().map_err(failed)?.len();
    let mut at = 0;
    while at + 8 <= file_len {
        let mut head = [0_u8; 16];
        let seen = (file_len - at).min(16) as usize;
        file.seek(SeekFrom::Start(at)).map_err(failed)?;
        file.read_exact(&mut head[..seen]).map_err(failed)?;
        let (head_len, size) = match be_u32(&head, 0) {
            0 => (8, file_len - at),
            1 => (16, be_u64(&head, 8)),
            size => (8, u64::from(size)),
        };
        if size < head_len || size > file_len - at {
            break;
        }
        if &head[4..8] == b"moov" {
            let len = size - head_len;
            if len > MOST {
                return Err("moov atom exceeds 64 MB limit".to_owned());
            }
            let mut moov = vec![0; len as usize];
            file.seek(SeekFrom::Start(at + head_len)).map_err(failed)?;
            file.read_exact(&mut moov).map_err(failed)?;
            return Ok(moov);
        }
        at += size;
    }
    Err("Missing moov atom".to_owned())
}

/// From an `mvhd` or `mdhd` box, which begin alike.
fn timescale_and_length(head: &[u8]) -> (u32, u64) {
    let (timescale, length) =
        if head.first() == Some(&1) { (be_u32(head, 20), be_u64(head, 24)) } else { (be_u32(head, 12), be_u32(head, 16).into()) };
    (timescale.max(1), length)
}

/// The entries of a table box, `N` numbers each. Never more than there are.
fn entries<const N: usize>(stbl: &[u8], tag: &[u8; 4]) -> Vec<[u32; N]> {
    let table = child(stbl, tag).unwrap_or_default();
    let all = table.get(8..).unwrap_or_default().as_chunks::<4>().0.as_chunks::<N>().0;
    all.iter().take(be_u32(table, 4) as usize).map(|e| e.map(u32::from_be_bytes)).collect()
}

/// The size of every sample. They may all be the same.
fn sample_sizes(stbl: &[u8]) -> Option<Vec<u32>> {
    const MOST: usize = 2_000_000;
    let table = child(stbl, b"stsz")?;
    let (same, count) = (be_u32(table, 4), be_u32(table, 8) as usize);
    if same > 0 {
        return (count <= MOST).then(|| vec![same; count]);
    }
    let sizes = table.get(12..).unwrap_or_default().as_chunks::<4>().0;
    Some(sizes.iter().take(count).map(|s| u32::from_be_bytes(*s)).collect())
}

fn read_samples(stbl: &[u8]) -> Option<Vec<MuxedSample>> {
    let sizes = sample_sizes(stbl)?;
    let mut chunks: Vec<u64> = entries::<1>(stbl, b"stco").into_iter().map(|[at]| at.into()).collect();
    chunks.extend(entries::<2>(stbl, b"co64").into_iter().map(|[hi, lo]| u64::from(hi) << 32 | u64::from(lo)));
    if sizes.is_empty() || chunks.is_empty() {
        return None;
    }
    let each = |runs: Vec<[u32; 2]>| runs.into_iter().flat_map(|[n, value]| std::iter::repeat_n(value, n as usize));
    let mut lengths = each(entries(stbl, b"stts")).map(|ticks| ticks.max(1)).chain(std::iter::repeat(1));
    let mut offsets = each(entries(stbl, b"ctts")).map(|v| v as i32).chain(std::iter::repeat(0));
    let keys: Vec<u32> = entries::<1>(stbl, b"stss").into_iter().map(|[n]| n).collect();

    // From this chunk on, so many samples in each.
    let mut in_chunks = entries::<3>(stbl, b"stsc").into_iter().peekable();
    let mut per_chunk = 1;
    let mut samples = Vec::with_capacity(sizes.len());
    let mut sizes = (1_u32..).zip(sizes);
    for (n, chunk) in (1_u32..).zip(chunks) {
        while let Some([_, count, _]) = in_chunks.next_if(|[first, ..]| *first <= n) {
            per_chunk = count;
        }
        let mut offset = chunk;
        for (no, size) in sizes.by_ref().take(per_chunk as usize) {
            samples.push(MuxedSample {
                offset,
                size,
                duration_ticks: lengths.next()?,
                cts_offset: offsets.next()?,
                is_sync: keys.is_empty() || keys.binary_search(&no).is_ok(),
            });
            offset = offset.checked_add(size.into())?;
        }
    }
    Some(samples)
}

fn parse_trak(trak: &[u8]) -> Option<ParsedTrack> {
    let media = child(trak, b"mdia")?;
    let stbl = child(child(media, b"minf")?, b"stbl")?;
    let samples = read_samples(stbl)?;
    let (timescale, mdhd_duration) = child(media, b"mdhd").map_or((90_000, 0), timescale_and_length);

    let handler = child(media, b"hdlr").unwrap_or_default();
    let is_video = handler.get(8..12) == Some(b"vide");
    let name = handler.get(24..).unwrap_or_default();
    let name = name.split(|b| *b == 0).next().unwrap_or_default();

    // Version and number of descriptions (8), then the first one.
    let stsd = child(stbl, b"stsd").unwrap_or_default();
    let kind = stsd.get(12..16).unwrap_or_default();
    let codec_label = match kind {
        b"hvc1" | b"hev1" => "HEVC".to_owned(),
        b"avc1" | b"avc3" => "H.264".to_owned(),
        b"av01" => "AV1".to_owned(),
        other => String::from_utf8_lossy(other).into_owned(),
    };
    let head = child(trak, b"tkhd").unwrap_or_default();
    let (mut width, mut height) = (be_u32(head, 76) >> 16, be_u32(head, 80) >> 16);
    if is_video && (width == 0 || height == 0) {
        (width, height) = (be_u16(stsd, 40).into(), be_u16(stsd, 42).into());
    }
    Some(ParsedTrack {
        is_video,
        width,
        height,
        timescale,
        mdhd_duration,
        stsd_box: box_bytes(*b"stsd", stsd),
        codec_label,
        handler_name: String::from_utf8_lossy(name).trim().to_owned(),
        samples,
    })
}

/// The header of an MKV; `None` for any other file.
fn mkv_head(path: &Path) -> Option<MkvHead> {
    let mut file = File::open(path).ok()?;
    is_mkv(&mut file).then(|| MkvHead::read(&mut file).ok())?
}

/// The names of a clip's sound tracks, in order.
pub fn probe_mp4_audio_track_names(path: &Path) -> Vec<String> {
    if let Some(head) = mkv_head(path) {
        return head.audio_names();
    }
    let tracks = read_movie(path).map(|m| m.tracks).unwrap_or_default();
    tracks.into_iter().filter(|t| !t.is_video).map(|t| t.handler_name).collect()
}

/// Works on MP4 and MKV.
pub fn probe_mp4_metadata(path: &Path) -> Result<Mp4Metadata, String> {
    if let Some(head) = mkv_head(path) {
        if let (Some(secs), Some((width, height, Some(fps), codec, track_count))) = (head.duration_secs, head.video()) {
            return Ok(Mp4Metadata { duration_secs: secs as f32, width, height, fps, codec: codec.to_owned(), track_count });
        }
    }
    let movie = read_movie(path)?;
    let video = movie.tracks.iter().find(|t| t.is_video).ok_or("No video track in MP4")?;

    let by_samples = video.secs(video.samples.iter().map(|s| u64::from(s.duration_ticks)).sum());
    let by_head = video.secs(video.mdhd_duration);
    let secs = if by_head > 0.0 {
        by_head
    } else if by_samples > 0.0 {
        by_samples
    } else {
        movie.duration as f64 / f64::from(movie.timescale)
    };
    if by_head > 0.0 && by_samples > 0.0 && (by_head - by_samples).abs() > by_head * 0.2 {
        let file = path.display();
        crate::log::warn_once("remuxer", &format!("{file} says {by_head:.2} s, but has frames for {by_samples:.2} s"));
    }
    let fps = if by_head <= 0.0 && video.samples.len() >= 2 {
        // Without a known length: the usual time between two frames.
        let mut ticks: Vec<u32> = video.samples[..video.samples.len() - 1].iter().map(|s| s.duration_ticks).collect();
        ticks.sort_unstable();
        f64::from(video.timescale) / f64::from(ticks[ticks.len() / 2].max(1))
    } else if secs > 0.05 {
        video.samples.len() as f64 / secs
    } else {
        60.0
    };
    Ok(Mp4Metadata {
        duration_secs: secs as f32,
        width: video.width,
        height: video.height,
        fps: fps.round().clamp(1.0, 1000.0) as u32,
        codec: video.codec_label.clone(),
        track_count: movie.tracks.len(),
    })
}

/// When the key frames are shown, in seconds.
pub fn probe_mp4_keyframe_times(path: &Path) -> Vec<f32> {
    let Some(video) = video_of(path) else { return Vec::new() };
    let mut times: Vec<f32> = video.shown().filter(|(_, s)| s.is_sync).map(|(t, _)| t.max(0.0) as f32).collect();
    times.sort_by(f32::total_cmp);
    times
}

/// Display time in seconds of every video frame, in order. Empty when the
/// file's index cannot be read.
pub fn probe_mp4_frame_times(path: &Path) -> Vec<f64> {
    let Some(video) = video_of(path) else { return Vec::new() };
    let mut times: Vec<f64> = video.shown().map(|(t, _)| t).collect();
    times.sort_by(f64::total_cmp);
    // Positive offsets that shift every frame are undone by an edit list.
    let first = times.first().copied().unwrap_or(0.0);
    times.iter_mut().for_each(|t| *t -= first);
    times
}

fn video_of(path: &Path) -> Option<ParsedTrack> {
    read_movie(path).ok()?.tracks.into_iter().find(|t| t.is_video)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn broken_boxes_end_the_list() {
        let good = box_bytes(*b"good", &[1, 2, 3]);
        let too_long = [&good[..], &[0, 0, 1, 0], b"long", &[0; 8]].concat();
        assert_eq!(iter_boxes(&too_long), [(*b"good", &[1, 2, 3][..])]);
        let too_short = [&good[..], &[0, 0, 0, 4], b"tiny"].concat();
        assert_eq!(iter_boxes(&too_short).len(), 1);
        let to_the_end = [&[0, 0, 0, 0], &b"last"[..], &[9, 9]].concat();
        assert_eq!(iter_boxes(&to_the_end), [(*b"last", &[9, 9][..])]);
        assert!(iter_boxes(&[0; 7]).is_empty());
        let huge = [&[0, 0, 0, 1], &b"huge"[..], &u64::MAX.to_be_bytes()].concat();
        assert!(iter_boxes(&huge).is_empty());
    }

    #[test]
    fn samples_are_found_in_their_chunks() {
        let table = |tag: &[u8; 4], numbers: &[u32]| {
            let body: Vec<u8> = [0].iter().chain(numbers).flat_map(|n| n.to_be_bytes()).collect();
            box_bytes(*tag, &body)
        };
        let stbl = [
            table(b"stsz", &[0, 5, 10, 20, 30, 40, 50]),
            table(b"stco", &[3, 1000, 2000, 3000]),
            // Two samples in the first chunk, one in the others.
            table(b"stsc", &[2, 1, 2, 1, 2, 1, 1]),
            table(b"stts", &[2, 1, 7, 99, 9]),
            table(b"stss", &[2, 1, 4]),
        ]
        .concat();
        let samples = read_samples(&stbl).unwrap();
        // The fifth has no chunk.
        assert_eq!(samples.iter().map(|s| s.offset).collect::<Vec<_>>(), [1000, 1010, 2000, 3000]);
        assert_eq!(samples.iter().map(|s| s.duration_ticks).collect::<Vec<_>>(), [7, 9, 9, 9]);
        assert_eq!(samples.iter().map(|s| s.is_sync).collect::<Vec<_>>(), [true, false, false, true]);
    }
}
