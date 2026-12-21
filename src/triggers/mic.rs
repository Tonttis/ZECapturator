//! Watching the microphone for a sudden loud moment: a peak level jumping far
//! above the recent average is worth a clip ("Loud mic"). Pure signal work on
//! the captured mic audio; nothing touches the game.

/// How quiet the average has to be before a jump counts, and how loud the jump
/// itself has to be (both 0..1 full scale).
const JUMP_MIN: f32 = 0.15;
const PEAK_MIN: f32 = 0.25;
/// The peak has to be this many times the recent average.
const RATIO: f32 = 2.2;
/// Seconds between two loud-mic clips, so one shout is one clip.
pub const REFRACTORY_SECS: f64 = 8.0;

/// The recent loudness average and the last spike, in seconds.
#[derive(Debug, Clone, PartialEq)]
pub struct MicSpike {
    baseline: f32,
    last: f64,
    last_spike: f64,
}

impl Default for MicSpike {
    fn default() -> Self {
        Self { baseline: 0.0, last: f64::NEG_INFINITY, last_spike: f64::NEG_INFINITY }
    }
}

impl MicSpike {
    /// Feeds one packet of mic sound (48 kHz stereo 16 bit) at `now_secs`;
    /// true when this packet carries a sudden loud moment.
    pub fn feed(&mut self, pcm: &[u8], now_secs: f64) -> bool {
        let peak = peak_level(pcm);
        let dt = if self.last == f64::NEG_INFINITY {
            0.0
        } else {
            (now_secs - self.last).clamp(0.0, 0.5)
        };
        self.last = now_secs;
        // The jump is judged against the baseline before this packet, so the
        // shout itself cannot raise the average and hide itself.
        let spike = peak >= PEAK_MIN
            && peak >= self.baseline * RATIO
            && peak - self.baseline >= JUMP_MIN
            && now_secs - self.last_spike >= REFRACTORY_SECS;
        if spike {
            self.last_spike = now_secs;
        }
        // The average follows the level with a two-second constant, so it is a
        // baseline and not a peak.
        let alpha = (1.0 - (-dt / 2.0).exp()) as f32;
        self.baseline += (peak - self.baseline) * alpha;
        spike
    }
}

/// The loudest sample in the packet, 0..1 full scale.
fn peak_level(pcm: &[u8]) -> f32 {
    let mut peak: f32 = 0.0;
    for chunk in pcm.chunks_exact(2) {
        let sample = i16::from_le_bytes([chunk[0], chunk[1]]).abs();
        if sample as f32 > peak {
            peak = sample as f32;
        }
    }
    peak / 32768.0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pcm(level: f32, samples: usize) -> Vec<u8> {
        let v = (level * 32768.0) as i16;
        v.to_le_bytes().repeat(samples)
    }

    #[test]
    fn a_sudden_loud_moment_is_a_spike() {
        let mut spike = MicSpike::default();
        for t in 0..20 {
            assert!(!spike.feed(&pcm(0.02, 960), t as f64));
        }
        // Quiet for a moment, then a shout.
        for t in 20..22 {
            assert!(!spike.feed(&pcm(0.01, 960), t as f64));
        }
        assert!(spike.feed(&pcm(0.6, 960), 22.0));
    }

    #[test]
    fn steady_loud_is_not_a_spike_again() {
        let mut spike = MicSpike::default();
        assert!(spike.feed(&pcm(0.6, 960), 0.0));
        // The average catches up within a few seconds; shouting on does not fire.
        for t in 1..20 {
            assert!(!spike.feed(&pcm(0.6, 960), t as f64));
        }
        // After the refractory and a quiet dip, a new shout fires once more.
        for t in 20..24 {
            spike.feed(&pcm(0.01, 960), t as f64);
        }
        assert!(spike.feed(&pcm(0.6, 960), 24.0));
    }

    #[test]
    fn one_shout_is_one_clip() {
        let mut spike = MicSpike::default();
        assert!(spike.feed(&pcm(0.6, 960), 0.0));
        // The same shout, still loud: the refractory holds it back.
        for t in 1..8 {
            assert!(!spike.feed(&pcm(0.6, 960), t as f64));
        }
    }

    #[test]
    fn quiet_stays_quiet() {
        let mut spike = MicSpike::default();
        for t in 0..30 {
            assert!(!spike.feed(&pcm(0.05, 960), t as f64));
        }
    }
}