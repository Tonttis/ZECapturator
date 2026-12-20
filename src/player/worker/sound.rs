//! The sound of a playing clip: loads the tracks on a thread of its own, then
//! keeps a little more than 0.1 s of mixed sound queued ahead of the picture.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::Duration;

use windows::Win32::System::Threading::{
    GetCurrentThread, SetThreadPriority, THREAD_PRIORITY, THREAD_PRIORITY_BELOW_NORMAL, THREAD_PRIORITY_LOWEST,
};

use super::super::audio_decode::{
    decode_audio_tracks, probe_audio_track_specs, AudioTrackInfo, Part, PreloadedAudioTrack,
};
use super::super::audio_mix::{mix_tracks_slice, ramp_gain};
use super::super::stretch::Stretch;
use crate::audio_out::PcmOut;

/// Long clips start with this much sound; the rest follows.
const FIRST_SECS: f32 = 10.0;
/// How far ahead of the picture sound is queued.
const AHEAD_SECS: f32 = 0.120;
/// 48 kHz stereo s16.
const BYTES_PER_SEC: f64 = 192_000.0;
/// 40 ms.
const CHUNK: usize = 7_680;

fn byte_at(secs: f32) -> usize {
    (f64::from(secs.max(0.0)) * 48_000.0) as usize * 4
}

struct Loaded {
    tracks: Vec<PreloadedAudioTrack>,
    out: Option<PcmOut>,
}

/// What the viewer wants to hear.
#[derive(Default)]
pub(super) struct Wishes {
    pub(super) muted: Vec<usize>,
    pub(super) volumes: Vec<(usize, f32)>,
    pub(super) mute_ranges: Vec<(usize, f32, f32)>,
}

pub(super) struct Sound {
    pub(super) wishes: Wishes,
    loader: Option<Receiver<Loaded>>,
    thread: Option<JoinHandle<()>>,
    tracks: Vec<PreloadedAudioTrack>,
    out: Option<PcmOut>,
    /// Length of the loaded sound, in bytes.
    end: usize,
    /// Next byte to queue, and the byte playing began at.
    cursor: usize,
    anchor: usize,
    /// Gains of the last chunk; the next one ramps on from them.
    gain: f32,
    gains: Vec<(usize, f32)>,
    stretch: Stretch,
    accum: Vec<i32>,
}

impl Sound {
    pub(super) fn load(path: PathBuf, dur_hint: f32, gain: Arc<AtomicU32>, cancel: Arc<AtomicBool>) -> Self {
        let (tx, rx) = mpsc::channel();
        let thread = thread::spawn(move || load(&path, dur_hint, gain, &cancel, &tx));
        Self {
            wishes: Wishes::default(),
            loader: Some(rx),
            thread: Some(thread),
            tracks: Vec::new(),
            out: None,
            end: 0,
            cursor: 0,
            anchor: 0,
            gain: 0.0,
            gains: Vec::new(),
            stretch: Stretch::default(),
            accum: vec![0; 8192],
        }
    }

    /// More sound is still to come.
    pub(super) fn loading(&self) -> bool {
        self.loader.is_some()
    }

    /// The first part is in, or there is none.
    pub(super) fn ready(&self) -> bool {
        self.loader.is_none() || !self.tracks.is_empty()
    }

    pub(super) fn secs(&self) -> f32 {
        (self.end as f64 / BYTES_PER_SEC) as f32
    }

    /// Takes over newly loaded sound, with the picture at `now`.
    pub(super) fn poll(&mut self, now: f32) -> Option<Vec<AudioTrackInfo>> {
        let loaded = match self.loader.as_ref()?.try_recv() {
            Ok(l) => l,
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => {
                self.loader = None;
                return None;
            }
        };
        let old_end = self.end;
        self.end = loaded.tracks.iter().map(|t| t.pcm.len()).max().unwrap_or(0) & !3;
        self.tracks = loaded.tracks;
        if loaded.out.is_some() {
            self.out = loaded.out;
        }
        // Already past (or nearly at) the end of the first part: carry on from
        // here. Otherwise the sound that is playing simply goes on.
        if byte_at(now) >= old_end.saturating_sub(19_200) {
            self.restart(now);
        }
        Some(self.tracks.iter().map(|t| t.info.clone()).collect())
    }

    pub(super) fn flush(&self) {
        if let Some(out) = &self.out {
            out.flush();
        }
    }

    /// Drops what is queued and goes on from `at`, with the gains as they are.
    pub(super) fn requeue(&mut self, at: f32) {
        self.flush();
        self.cursor = byte_at(at).min(self.end);
        self.anchor = self.cursor;
    }

    /// Starts afresh at `at`, faded in so it does not pop.
    pub(super) fn restart(&mut self, at: f32) {
        self.requeue(at);
        self.gain = 0.0;
        self.gains.clear();
    }

    /// The moment of the clip that is being heard.
    pub(super) fn heard(&self, rate: f32) -> Option<f32> {
        let played = self.out.as_ref().filter(|_| self.end > 0)?.played_bytes();
        (played > 0).then(|| ((self.anchor as f64 + played as f64 * f64::from(rate)) / BYTES_PER_SEC) as f32)
    }

    /// Queues sound for a picture at `now`.
    pub(super) fn feed(&mut self, now: f32, rate: f32) {
        let Self { wishes, tracks, out: Some(out), end, cursor, gain, gains, stretch, accum, .. } = self else {
            return;
        };
        let end = *end;
        let want = byte_at(now + AHEAD_SECS * rate).min(end);
        let mut mix = |from, to, gain: &mut f32, gains: &mut Vec<(usize, f32)>| {
            mix_tracks_slice(
                tracks,
                &wishes.muted,
                &wishes.volumes,
                &wishes.mute_ranges,
                from,
                to,
                1.0,
                gain,
                gains,
                accum,
            )
        };
        if (rate - 1.0).abs() < 0.001 {
            while *cursor < want {
                let to = match *cursor + CHUNK {
                    full if full <= want => full,
                    _ if want == end => end,
                    _ => break,
                };
                out.push_pcm(&mix(*cursor, to, gain, gains));
                *cursor = to;
            }
            return;
        }
        if stretch.cursor() & !3 != *cursor {
            stretch.restart(*cursor);
        }
        while *cursor < want {
            // The pieces overlap, so each is mixed at fixed gains: the crossfade
            // smooths track changes, and the start is faded in afterwards.
            let mut pcm = stretch.step(rate, |from, to| mix(from, to, &mut 1.0, &mut Vec::new()));
            ramp_gain(&mut pcm, *gain, 1.0);
            *gain = 1.0;
            out.push_pcm(&pcm);
            *cursor = stretch.cursor();
        }
    }
}

impl Drop for Sound {
    fn drop(&mut self) {
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn load(path: &Path, dur_hint: f32, gain: Arc<AtomicU32>, cancel: &AtomicBool, tx: &Sender<Loaded>) {
    let priority = |p: THREAD_PRIORITY| unsafe {
        let _ = SetThreadPriority(GetCurrentThread(), p);
    };
    let cancelled = || cancel.load(Ordering::Acquire);
    priority(THREAD_PRIORITY_BELOW_NORMAL);
    let specs = probe_audio_track_specs(path, cancel);
    if specs.is_empty() {
        return;
    }
    let in_parts = dur_hint > FIRST_SECS + 1.0;
    let first = if in_parts { Part::First(FIRST_SECS) } else { Part::All(dur_hint) };
    let tracks = decode_audio_tracks(path, &specs, first, false, cancel);
    if tracks.is_empty() || cancelled() {
        return;
    }
    if tx.send(Loaded { tracks, out: Some(PcmOut::open(gain)) }).is_err() || !in_parts {
        return;
    }
    // Let the picture start first.
    for _ in 0..8 {
        if cancelled() {
            return;
        }
        thread::sleep(Duration::from_millis(20));
    }
    priority(THREAD_PRIORITY_LOWEST);
    let tracks = decode_audio_tracks(path, &specs, Part::All(dur_hint), true, cancel);
    if !tracks.is_empty() && !cancelled() {
        let _ = tx.send(Loaded { tracks, out: None });
    }
}
