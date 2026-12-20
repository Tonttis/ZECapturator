//! Lines captured audio packets up with the video and mixes layers, as 48 kHz stereo PCM.
//! Pure maths: must not do I/O or call Windows APIs.

use crate::ring_buffer::EncodedPacket;

pub(super) fn video_timeline_span(video_pkts: &[&EncodedPacket]) -> (i64, usize) {
    let v_start = video_pkts
        .iter()
        .map(|p| p.pts_100ns)
        .min()
        .unwrap_or(0);
    let v_end = video_pkts
        .iter()
        .map(|p| p.pts_100ns.saturating_add(p.duration_100ns))
        .max()
        .unwrap_or(v_start);
    let span_100ns = (v_end - v_start).max(100_000);
    let total_frames = (((span_100ns as i128 * 48_000) / 10_000_000) as usize).max(480);
    (v_start, total_frames)
}

struct Placed<'a> {
    /// Where it goes, what part of the packet is left out, and its length, in
    /// samples.
    at: usize,
    skip: usize,
    len: usize,
    packet: &'a EncodedPacket,
}

/// One captured sound track, laid out along the video. Read in pieces, so a
/// recording of hours takes no more memory than a short clip.
pub(super) struct TimelineTrack<'a> {
    placed: Vec<Placed<'a>>,
    /// Pieces are read in order; the packets before this one are done.
    next: usize,
}

impl<'a> TimelineTrack<'a> {
    pub(super) fn new(pkts: &[&'a EncodedPacket], v_start: i64, total_frames: usize) -> Self {
        let mut placed = Vec::with_capacity(pkts.len());
        let mut cursor: Option<usize> = None;
        let samples = |t: i64| ((i128::from(t.max(0)) * 48_000) / 10_000_000) as usize;
        for p in pkts {
            let raw = p.data.len() / 4;
            let skip = samples(v_start - p.pts_100ns);
            if raw == 0 || skip >= raw || p.pts_100ns + p.duration_100ns <= v_start {
                continue;
            }
            let target = samples(p.pts_100ns - v_start);
            // Small clock jitter is ignored, or it would click.
            let at = cursor.filter(|c| c.abs_diff(target) <= 48).unwrap_or(target);
            if at >= total_frames {
                break;
            }
            let len = (raw - skip).min(total_frames - at);
            cursor = Some(at + len);
            placed.push(Placed { at, skip, len, packet: p });
        }
        placed.sort_by_key(|p| p.at);
        Self { placed, next: 0 }
    }

    pub(super) fn rewind(&mut self) {
        self.next = 0;
    }

    /// Fills `buf` with the samples from `from` on; silence where there is none.
    pub(super) fn read(&mut self, from: usize, buf: &mut [u8]) -> Result<(), String> {
        buf.fill(0);
        let to = from + buf.len() / 4;
        while self.placed.get(self.next).is_some_and(|p| p.at + p.len <= from) {
            self.next += 1;
        }
        for p in self.placed[self.next..].iter().take_while(|p| p.at < to) {
            let (a, b) = (p.at.max(from), (p.at + p.len).min(to));
            if a >= b {
                continue;
            }
            let data = p.packet.data.read()?;
            let src = (p.skip + a - p.at) * 4;
            buf[(a - from) * 4..(b - from) * 4].copy_from_slice(&data[src..src + (b - a) * 4]);
        }
        Ok(())
    }
}

pub(super) fn mix_pcm_layers(layers: &[&[u8]]) -> Vec<u8> {
    let max_len = layers.iter().map(|l| l.len()).max().unwrap_or(0) & !3;
    if max_len == 0 {
        return Vec::new();
    }
    let mut accum = vec![0_i32; max_len / 2];
    let mut max_abs = 0_i32;
    for layer in layers {
        let usable = layer.len().min(max_len) & !1;
        for (idx, ch) in layer[..usable].as_chunks::<2>().0.iter().enumerate() {
            let v = accum[idx] + i16::from_le_bytes([ch[0], ch[1]]) as i32;
            accum[idx] = v;
            let a = v.abs();
            if a > max_abs {
                max_abs = a;
            }
        }
    }
    let scale = if max_abs > i16::MAX as i32 {
        i16::MAX as f32 / max_abs as f32
    } else {
        1.0_f32
    };
    let mut out = vec![0_u8; max_len];
    for (idx, dst) in out.as_chunks_mut::<2>().0.iter_mut().enumerate() {
        let scaled = if scale < 1.0 {
            (accum[idx] as f32 * scale).round() as i32
        } else {
            accum[idx]
        };
        let s = scaled.clamp(i16::MIN as i32, i16::MAX as i32) as i16;
        let b = s.to_le_bytes();
        dst[0] = b[0];
        dst[1] = b[1];
    }
    out
}
