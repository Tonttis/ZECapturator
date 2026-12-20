//! Plays sound slower or faster at its normal pitch (for playback speeds
//! other than 1x). Short pieces of the source are laid over each other; each
//! piece is nudged to where its waveform lines up best with the one before
//! (WSOLA), so voices stay natural. Must not do I/O or hold state other than
//! the overlap between two pieces.

/// Frames per output piece, and the length of each crossfade (20 ms).
const HOP: usize = 960;
/// How far a piece may move to line up (10 ms each way).
const SEEK: usize = 480;

#[derive(Default)]
pub(crate) struct Stretch {
    /// Where the next piece comes from, in source frames.
    pos: f64,
    /// What would have followed the last piece; the next one fades in over it.
    tail: Vec<[i16; 2]>,
}

impl Stretch {
    /// Byte position in the source (48 kHz stereo s16) of the next piece.
    pub(crate) fn cursor(&self) -> usize {
        self.pos as usize * 4
    }

    /// Starts over at a source position, with nothing to overlap.
    pub(crate) fn restart(&mut self, cursor: usize) {
        self.pos = (cursor / 4) as f64;
        self.tail.clear();
    }

    /// The next 20 ms of output. `fetch(start, end)` returns the source bytes
    /// of that range, silence past its end.
    pub(crate) fn step(&mut self, rate: f32, mut fetch: impl FnMut(usize, usize) -> Vec<u8>) -> Vec<u8> {
        let nominal = self.pos as usize;
        let from = nominal.saturating_sub(SEEK);
        let bytes = fetch(from * 4, (nominal + SEEK + HOP * 2) * 4);
        let src: Vec<[i16; 2]> = bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|f| [i16::from_le_bytes([f[0], f[1]]), i16::from_le_bytes([f[2], f[3]])])
            .collect();
        let at = if self.tail.is_empty() {
            nominal - from
        } else {
            best_match(&self.tail, &src, src.len().saturating_sub(HOP * 2))
        };
        let mut out = Vec::with_capacity(HOP * 4);
        for i in 0..HOP {
            let new = src.get(at + i).copied().unwrap_or_default();
            let w = (i as f32 + 0.5) / HOP as f32;
            for ch in 0..2 {
                let v = match self.tail.get(i) {
                    Some(old) => old[ch] as f32 * (1.0 - w) + new[ch] as f32 * w,
                    None => new[ch] as f32,
                };
                out.extend_from_slice(&(v as i16).to_le_bytes());
            }
        }
        self.tail = (HOP..HOP * 2).map(|i| src.get(at + i).copied().unwrap_or_default()).collect();
        self.pos += HOP as f64 * f64::from(rate);
        out
    }
}

/// Offset in `src` (0..=max) whose waveform follows on best from `tail`.
fn best_match(tail: &[[i16; 2]], src: &[[i16; 2]], max: usize) -> usize {
    let mono = |f: &[i16; 2]| (f[0] as f32 + f[1] as f32) * 0.5;
    let score = |at: usize, step: usize| {
        let (mut dot, mut energy) = (0.0_f32, 1.0_f32);
        for i in (0..tail.len()).step_by(step) {
            let Some(s) = src.get(at + i) else { break };
            let s = mono(s);
            dot += s * mono(&tail[i]);
            energy += s * s;
        }
        dot / energy.sqrt()
    };
    let pick = |range: std::ops::RangeInclusive<usize>, by: usize, step: usize| {
        range.step_by(by).map(|at| (at, score(at, step))).max_by(|a, b| a.1.total_cmp(&b.1)).map_or(0, |b| b.0)
    };
    // Rough first, then exact around the best spot.
    let rough = pick(0..=max, 6, 6);
    pick(rough.saturating_sub(6)..=(rough + 6).min(max), 1, 3)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(freq: f32, secs: f32) -> Vec<u8> {
        (0..(secs * 48_000.0) as usize)
            .flat_map(|i| {
                let s = ((i as f32 * freq * std::f32::consts::TAU / 48_000.0).sin() * 10_000.0) as i16;
                [s.to_le_bytes(), s.to_le_bytes()].concat()
            })
            .collect()
    }

    #[test]
    fn keeps_pitch_and_changes_length() {
        let src = tone(440.0, 3.0);
        for rate in [0.25_f32, 0.5, 1.5, 2.0] {
            let mut st = Stretch::default();
            let mut out: Vec<i16> = Vec::new();
            for _ in 0..40 {
                let piece = st.step(rate, |a, b| {
                    let mut v = src[a.min(src.len())..b.min(src.len())].to_vec();
                    v.resize(b - a, 0);
                    v
                });
                out.extend(piece.as_chunks::<4>().0.iter().map(|f| i16::from_le_bytes([f[0], f[1]])));
            }
            // 40 pieces of 20 ms from 0.8 s * rate of source.
            assert_eq!(out.len(), 40 * HOP);
            assert!((st.cursor() as f32 / 4.0 - 40.0 * HOP as f32 * rate).abs() < 2.0);
            let ups = out.windows(2).filter(|w| w[0] < 0 && w[1] >= 0).count() as f32 / 0.8;
            assert!((ups - 440.0).abs() < 8.0, "pitch at {rate}x is {ups} Hz");
            let jump = out.windows(2).map(|w| (w[1] as i32 - w[0] as i32).abs()).max().unwrap();
            assert!(jump < 900, "step of {jump} at {rate}x would click");
        }
    }
}
