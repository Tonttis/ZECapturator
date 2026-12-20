//! Turns captured packets into the clips to save. Video recorded with the same
//! format becomes one part, also across a restarted encoder or a window
//! switch; a changed format (other size, other codec) starts a new part.
//! Pure data work: must not write files.

use super::EncodedPacket;
use crate::config::VideoCodec;

/// Longest pause in the video that is kept as a still picture (a fullscreen
/// switch, a reopened encoder). Longer ones are cut out: the PC slept, or
/// nothing was being captured.
pub const MAX_HELD_GAP_100NS: i64 = 10 * 10_000_000;

/// Parts shorter than this are only saved when there is nothing longer.
pub const MIN_PART_SECS: f64 = 3.0;

/// More separate files than this from one key press help nobody.
const MAX_PARTS: usize = 3;

/// What a stretch of video was encoded as.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct StreamFormat {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub codec: VideoCodec,
}

/// Pauses that were cut out: where the video went on, and the time skipped.
#[derive(Debug, Clone, Default)]
pub struct Gaps(Vec<(i64, i64)>);

impl Gaps {
    pub fn add(&mut self, resumes_at: i64, len: i64) {
        self.0.push((resumes_at, len));
    }

    /// A capture time without the pauses before it.
    pub fn squeeze(&self, pts: i64) -> i64 {
        pts - self.0.iter().filter(|(at, _)| *at <= pts).map(|(_, len)| len).sum::<i64>()
    }

    pub fn skips(&self, pts: i64) -> bool {
        self.0.iter().any(|&(at, len)| pts < at && pts >= at - len)
    }

    /// Forgets pauses before the oldest packet; times stay comparable.
    pub fn forget_before(&mut self, pts: i64) {
        self.0.retain(|&(at, _)| at > pts);
    }
}

/// One clip's worth of packets, starting on a keyframe. Times are capture
/// times without the pauses.
#[derive(Debug, Clone)]
pub struct FootagePart {
    pub format: StreamFormat,
    pub packets: Vec<EncodedPacket>,
    pub gaps: Gaps,
    /// Start and end of the video.
    pub start_100ns: i64,
    pub end_100ns: i64,
}

impl FootagePart {
    pub fn secs(&self) -> f64 {
        (self.end_100ns - self.start_100ns) as f64 / 10_000_000.0
    }

    /// Where a moment of the capture clock is in this part, if it is in it.
    pub fn offset_of(&self, capture_time: i64) -> Option<i64> {
        let t = self.gaps.squeeze(capture_time);
        (t >= self.start_100ns && t < self.end_100ns).then(|| t - self.start_100ns)
    }
}

/// The parameter sets a keyframe carries: two streams with the same ones can
/// follow each other in one file.
fn header_of(key: &EncodedPacket, codec: VideoCodec) -> Vec<u8> {
    let Ok(data) = key.data.read() else { return Vec::new() };
    match codec {
        VideoCodec::H264 | VideoCodec::Hevc => {
            let mut out = Vec::new();
            for nal in crate::remuxer::annex_b_nals(&data) {
                let is_set = match codec {
                    VideoCodec::H264 => matches!(nal.first().map_or(0, |b| b & 0x1F), 7 | 8),
                    _ => matches!(nal.first().map_or(0, |b| (b >> 1) & 0x3F), 32..=34),
                };
                if is_set && !out.windows(nal.len()).any(|w| w == nal) {
                    out.extend_from_slice(nal);
                }
            }
            out
        }
        VideoCodec::Av1 => crate::remuxer::av1_sequence_header(&data).unwrap_or_default(),
    }
}

struct Stretch {
    format: StreamFormat,
    header: Vec<u8>,
    video: Vec<EncodedPacket>,
}

/// Sorts packets into parts, oldest first. `video` holds each stretch between
/// two encoder starts, `audio` everything else; with `keep_from` the video
/// starts at the last keyframe at or before that (squeezed) time.
pub fn build_parts(
    video: Vec<(StreamFormat, Vec<EncodedPacket>)>,
    audio: Vec<EncodedPacket>,
    keep_from: impl Fn(i64) -> i64,
) -> Vec<FootagePart> {
    let mut stretches: Vec<Stretch> = Vec::new();
    for (format, mut pkts) in video {
        let Some(key) = pkts.iter().position(|p| p.is_idr_keyframe && !p.data.is_empty()) else { continue };
        pkts.drain(..key);
        let header = header_of(&pkts[0], format.codec);
        match stretches.last_mut() {
            Some(prev) if prev.format == format && prev.header == header => {
                // Nothing may play twice or run backwards at the seam.
                let end = prev.video.last().map_or(i64::MIN, |p| p.pts_100ns);
                prev.video.extend(pkts.into_iter().filter(|p| p.pts_100ns > end));
            }
            _ => stretches.push(Stretch { format, header, video: pkts }),
        }
    }

    // Pauses, over all stretches together: the window counts recorded time.
    let mut gaps = Gaps::default();
    let mut prev_end: Option<i64> = None;
    for p in stretches.iter().flat_map(|s| &s.video) {
        if let Some(end) = prev_end {
            if p.pts_100ns - end > MAX_HELD_GAP_100NS {
                gaps.add(p.pts_100ns, p.pts_100ns - end);
            }
        }
        prev_end = Some(prev_end.unwrap_or(i64::MIN).max(p.pts_100ns + p.duration_100ns));
    }
    let Some(newest) = prev_end else { return Vec::new() };
    let keep_from = keep_from(gaps.squeeze(newest));

    let shift = |mut p: EncodedPacket| {
        p.pts_100ns = gaps.squeeze(p.pts_100ns);
        p.dts_100ns = gaps.squeeze(p.dts_100ns);
        p
    };
    let mut parts = Vec::new();
    for s in stretches {
        let mut v: Vec<EncodedPacket> = s.video.into_iter().map(shift).collect();
        let end = v.iter().map(|p| p.pts_100ns + p.duration_100ns).max().unwrap_or(0);
        if end <= keep_from {
            continue;
        }
        let first = v.iter().rposition(|p| p.is_idr_keyframe && p.pts_100ns <= keep_from).unwrap_or(0);
        v.drain(..first);
        let start = v[0].pts_100ns;
        parts.push(FootagePart { format: s.format, packets: v, gaps: gaps.clone(), start_100ns: start, end_100ns: end });
    }
    for a in audio {
        if gaps.skips(a.pts_100ns) {
            continue;
        }
        let a = shift(a);
        let (from, to) = (a.pts_100ns, a.pts_100ns + a.duration_100ns);
        // A packet on the seam of two parts belongs to both.
        for part in parts.iter_mut().filter(|p| to > p.start_100ns && from < p.end_100ns) {
            part.packets.push(a.clone());
        }
    }
    parts
}

/// Picks what is worth saving, oldest first: every part of a useful length,
/// or the longest one when all are short.
pub fn useful_parts(mut parts: Vec<FootagePart>) -> Vec<FootagePart> {
    if parts.len() < 2 {
        return parts;
    }
    parts.sort_by(|a, b| b.secs().total_cmp(&a.secs()));
    let useful = parts.iter().filter(|p| p.secs() >= MIN_PART_SECS).count();
    parts.truncate(useful.clamp(1, MAX_PARTS));
    parts.sort_by_key(|p| p.start_100ns);
    parts
}
