//! Sound markers: a short sound the user picked from a clip becomes a template
//! of band energies, and the audio being captured is watched for the same
//! shape. Nothing is decoded twice; the game audio that is already captured
//! feeds it.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

/// Everything is 48 kHz stereo 16 bit, like the captured packets.
pub const RATE: usize = 48_000;
/// Samples of one frame of the picture.
pub const FRAME: usize = 512;
/// How far the live picture slides per frame.
pub const FRAME_HOP: usize = 256;
/// Band energies per frame.
pub const BANDS: usize = 24;
/// How similar two pictures have to be to count as the same sound.
pub const THRESHOLD: f32 = 0.8;
/// How long the same marker waits before it may fire again.
pub const REFRACTORY_SECS: f64 = 5.0;
/// How much of a clip's sound one marker listens to.
pub const MARKER_WINDOW_SECS: f32 = 0.75;
/// A frame quieter than this (band energy, before normalising) is skipped.
pub const NOISE_FLOOR: f32 = 4.0;
/// The first frame of a candidate has to be this similar to the template's
/// first frame before the whole candidate is compared.
pub const COARSE: f32 = 0.5;

/// Log-spaced band centres, 125 Hz to 8 kHz.
fn centres() -> &'static [f32; BANDS] {
    static C: OnceLock<[f32; BANDS]> = OnceLock::new();
    C.get_or_init(|| {
        let mut out = [0.0_f32; BANDS];
        for (i, band) in out.iter_mut().enumerate() {
            let t = i as f32 / (BANDS - 1) as f32;
            *band = 125.0 * (64.0_f32).powf(t);
        }
        out
    })
}

fn window() -> &'static [f32] {
    static W: OnceLock<Vec<f32>> = OnceLock::new();
    W.get_or_init(|| {
        let span = (FRAME - 1) as f32;
        (0..FRAME)
            .map(|i| 0.5 * (1.0 - (2.0 * std::f32::consts::PI * (i as f32) / span).cos()))
            .collect()
    })
}

/// Stereo 16 bit to one channel of floats.
pub fn to_mono(pcm: &[u8]) -> Vec<f32> {
    pcm.as_chunks::<4>()
        .0
        .iter()
        .map(|f| {
            let l = i16::from_le_bytes([f[0], f[1]]) as f32;
            let r = i16::from_le_bytes([f[2], f[3]]) as f32;
            (l + r) / 2.0 / 32_768.0
        })
        .collect()
}

/// The energy of one frequency over a windowed run of samples.
fn goertzel(samples: &[f32], window: &[f32], freq: f32) -> f32 {
    let coeff = 2.0 * (std::f32::consts::PI * freq / RATE as f32).cos();
    let (mut s1, mut s2) = (0.0, 0.0);
    for (i, &x) in samples.iter().enumerate() {
        let s = x * window[i] + coeff * s1 - s2;
        s2 = s1;
        s1 = s;
    }
    s1 * s1 + s2 * s2 - coeff * s1 * s2
}

/// One frame: band energies made unit long so pictures compare by direction,
/// and how loud the frame was before that.
pub fn frame(samples: &[f32]) -> Option<(Vec<f32>, f32)> {
    if samples.len() < FRAME {
        return None;
    }
    let w = window();
    let mut bands: Vec<f32> = centres().iter().map(|&f| goertzel(&samples[..FRAME], w, f)).collect();
    let raw: f32 = bands.iter().map(|b| b * b).sum();
    let norm = raw.sqrt();
    if norm <= 0.0 {
        return None;
    }
    for b in &mut bands {
        *b /= norm;
    }
    Some((bands, raw))
}

/// The frames of a run of mono samples, one per FRAME_HOP.
pub fn envelope(mono: &[f32]) -> Vec<Vec<f32>> {
    let mut out = Vec::new();
    let mut at = 0;
    while at + FRAME <= mono.len() {
        if let Some((f, _)) = frame(&mono[at..at + FRAME]) {
            out.push(f);
        }
        at += FRAME_HOP;
    }
    out
}

/// The template of a sound inside a decoded clip: mono samples start at
/// `start_secs`, `window_secs` long.
pub fn template(pcm: &[u8], start_secs: f32, window_secs: f32) -> Option<Vec<Vec<f32>>> {
    let mono = to_mono(pcm);
    let start = (start_secs.max(0.0) * RATE as f32) as usize;
    let end = ((start_secs + window_secs) * RATE as f32) as usize;
    if end <= start || end > mono.len() {
        return None;
    }
    let frames = envelope(&mono[start..end]);
    (frames.len() >= 8).then_some(frames)
}

/// Watches one marker's sound in a live audio stream.
pub struct Matcher {
    template: Vec<Vec<f32>>,
    buf: Vec<f32>,
    /// Recent frames with how loud each was.
    recent: Vec<(Vec<f32>, f32)>,
    last_fire: Option<f64>,
}

impl Matcher {
    pub fn new(template: Vec<Vec<f32>>) -> Self {
        Self { template, buf: Vec::new(), recent: Vec::new(), last_fire: None }
    }

    /// Feeds captured mono samples; `true` when the sound came through now.
    pub fn feed(&mut self, mono: &[f32], now_secs: f64) -> bool {
        self.buf.extend_from_slice(mono);
        let cap = RATE / FRAME_HOP * 2;
        while self.buf.len() >= FRAME + FRAME_HOP {
            if let Some(f) = frame(&self.buf[..FRAME]) {
                self.recent.push(f);
                if self.recent.len() > cap {
                    self.recent.drain(..self.recent.len() - cap);
                }
            }
            self.buf.drain(..FRAME_HOP);
        }
        self.hits(now_secs)
    }

    fn hits(&self, now_secs: f64) -> bool {
        if self.recent.len() < self.template.len() {
            return false;
        }
        if self.last_fire.is_some_and(|t| now_secs - t < REFRACTORY_SECS) {
            return false;
        }
        let n = self.template.len();
        for at in 0..=(self.recent.len() - n) {
            // Silence skips the comparison entirely.
            if self.recent[at].1 < NOISE_FLOOR {
                continue;
            }
            // A candidate whose start does not look like the sound's start is
            // skipped before the whole window is compared.
            let start: f32 = self.recent[at].0.iter().zip(self.template[0].iter()).map(|(a, b)| a * b).sum();
            if start < COARSE {
                continue;
            }
            let score: f32 = (0..n)
                .map(|i| {
                    self.recent[at + i].0.iter().zip(self.template[i].iter()).map(|(a, b)| a * b).sum::<f32>()
                })
                .sum::<f32>()
                / n as f32;
            if score >= THRESHOLD {
                return true;
            }
        }
        false
    }

    /// Records that the marker fired, so it waits out the refractory time.
    pub fn fired(&mut self, now_secs: f64) {
        self.last_fire = Some(now_secs);
    }
}

/// One stored marker.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Marker {
    pub game: String,
    pub name: String,
    pub created_unix: i64,
    pub frames: Vec<Vec<f32>>,
}

/// What the window shows about a marker.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MarkerInfo {
    pub game: String,
    pub name: String,
    pub created_unix: i64,
}

fn slug(text: &str) -> String {
    text.chars()
        .map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '_' })
        .collect()
}

pub fn markers_dir() -> PathBuf {
    crate::config::AppConfig::app_data_dir().join("markers")
}

pub fn save_marker(dir: &Path, marker: &Marker) -> Result<PathBuf, String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("marker folder: {e}"))?;
    let path = dir.join(format!("{}.toml", slug(&format!("{}-{}", marker.game, marker.name))));
    let text = toml::to_string_pretty(marker).map_err(|e| format!("marker file: {e}"))?;
    std::fs::write(&path, text).map_err(|e| format!("marker file: {e}"))?;
    Ok(path)
}

pub fn load_markers(dir: &Path) -> Vec<Marker> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut out: Vec<Marker> = entries
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "toml"))
        .filter_map(|e| std::fs::read_to_string(e.path()).ok())
        .filter_map(|text| toml::from_str::<Marker>(&text).ok())
        .collect();
    out.sort_by_key(|m| m.created_unix);
    out
}

pub fn infos(markers: &[Marker]) -> Vec<MarkerInfo> {
    markers
        .iter()
        .map(|m| MarkerInfo { game: m.game.clone(), name: m.name.clone(), created_unix: m.created_unix })
        .collect()
}

pub fn remove_marker(dir: &Path, game: &str, name: &str) -> bool {
    std::fs::remove_file(dir.join(format!("{}.toml", slug(&format!("{game}-{name}"))))).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A short tone, stereo 16 bit.
    fn tone(freq: f32, secs: f32) -> Vec<u8> {
        let frames = (RATE as f32 * secs) as usize;
        (0..frames)
            .flat_map(|i| {
                let v = (2.0 * std::f32::consts::PI * freq * i as f32 / RATE as f32).sin();
                let s = (v * 20_000.0) as i16;
                [s, s].map(|b| b.to_le_bytes()).concat()
            })
            .collect()
    }

    #[test]
    fn mono_mixes_the_sides() {
        // Opposite sides cancel; the same side adds up and halves.
        let pcm: Vec<u8> = [100_i16, -100, -100, 100].iter().flat_map(|s| s.to_le_bytes()).collect();
        assert_eq!(to_mono(&pcm), vec![0.0, 0.0]);
        let pair: Vec<u8> = [100_i16, 300].iter().flat_map(|s| s.to_le_bytes()).collect();
        assert_eq!(to_mono(&pair), vec![200.0 / 32_768.0]);
    }

    #[test]
    fn the_same_sound_matches_and_another_does_not() {
        let pcm = tone(440.0, 1.0);
        let template = template(&pcm, 0.2, 0.5).expect("a template");
        let template_len = template.len();
        let mut matcher = Matcher::new(template.clone());
        // Silence first, then the sound: it has to come through.
        matcher.feed(&to_mono(&tone(200.0, 0.3)), 0.0);
        let fired = matcher.feed(&to_mono(&tone(440.0, 0.6)), 1.0);
        assert!(fired, "the marker did not hear its own sound");
        assert!(matcher.recent.len() > template_len);

        let mut other = Matcher::new(template);
        assert!(!other.feed(&to_mono(&tone(2000.0, 0.6)), 1.0), "another sound fired");
    }

    #[test]
    fn the_refractory_waits() {
        let pcm = tone(440.0, 1.0);
        let template = template(&pcm, 0.2, 0.5).expect("a template");
        let mut matcher = Matcher::new(template);
        matcher.feed(&to_mono(&tone(440.0, 0.6)), 10.0);
        matcher.fired(10.0);
        // The same sound again right after: nothing.
        assert!(!matcher.feed(&to_mono(&tone(440.0, 0.6)), 12.0));
    }

    #[test]
    fn a_short_sound_is_no_template() {
        let pcm = tone(440.0, 0.2);
        assert!(template(&pcm, 0.0, 0.5).is_none());
        assert!(template(&pcm, 0.9, 0.5).is_none());
    }

    #[test]
    fn markers_survive_the_file() {
        let dir = crate::test_dir::TestDir::new("markers");
        let marker = Marker {
            game: "Counter-Strike 2".to_owned(),
            name: "kill confirm".to_owned(),
            created_unix: crate::triggers::now_unix(),
            frames: vec![vec![0.5, -0.5], vec![0.25, 0.75]],
        };
        let path = save_marker(&dir, &marker).expect("saved");
        assert!(path.ends_with("counter_strike_2_kill_confirm.toml"));
        let loaded = load_markers(&dir);
        assert_eq!(loaded, vec![marker]);
        assert_eq!(infos(&loaded)[0].name, "kill confirm");
        assert!(remove_marker(&dir, "Counter-Strike 2", "kill confirm"));
        assert!(load_markers(&dir).is_empty());
    }
}