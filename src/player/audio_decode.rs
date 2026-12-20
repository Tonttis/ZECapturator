//! Finds a clip's audio tracks and decodes them to 48 kHz stereo PCM, with
//! waveform peaks. Mixes and plays nothing.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

use windows::Win32::Media::MediaFoundation::*;

use crate::mf::{open_reader, MediaFoundation};

/// The most sound of one track that is kept: 12 minutes.
const MOST: usize = 128 * 1024 * 1024;
/// 48 kHz, stereo, 16 bit.
const BYTES_PER_SEC: f32 = 192_000.0;

/// How much to decode.
#[derive(Clone, Copy)]
pub(super) enum Part {
    /// The first seconds only.
    First(f32),
    /// All of it; about this long.
    All(f32),
    /// Up to this many seconds.
    To(f32),
}

/// The sound of one stream. Media Foundation must run on this thread. With
/// `gently` it pauses again and again, to leave time for the picture.
fn decode_stream(path: &Path, stream: u32, part: Part, gently: bool, cancel: &AtomicBool) -> Option<Vec<u8>> {
    let reader = open_reader(path, None).ok()?;
    choose_pcm(&reader, stream).ok()?;
    let (about, end) = match part {
        Part::First(secs) => (secs + 2.0, (f64::from(secs) * 1e7) as i64),
        Part::All(secs) => (secs.max(1.0) + 1.0, i64::MAX),
        Part::To(secs) => (secs.max(0.0) + 1.0, (f64::from(secs.max(0.0)) * 1e7) as i64),
    };
    let mut pcm = Vec::new();
    let _ = pcm.try_reserve_exact(((about * BYTES_PER_SEC) as usize).min(MOST));
    for n in 1_u32.. {
        if cancel.load(Ordering::Acquire) || pcm.len() >= MOST {
            break;
        }
        if gently && n.is_multiple_of(64) {
            thread::sleep(Duration::from_millis(1));
        }
        let (mut flags, mut at, mut sample) = (0, 0, None);
        // SAFETY: a plain call with room for its answers.
        let read = unsafe { reader.ReadSample(stream, 0, None, Some(&mut flags), Some(&mut at), Some(&mut sample)) };
        if read.is_err() || flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 || at > end {
            break;
        }
        // SAFETY: read between locking and unlocking, up to the given length.
        unsafe {
            let Some(Ok(buffer)) = sample.map(|s| s.ConvertToContiguousBuffer()) else { continue };
            let (mut data, mut len) = (std::ptr::null_mut(), 0);
            if buffer.Lock(&mut data, None, Some(&mut len)).is_ok() {
                if !data.is_null() {
                    pcm.extend_from_slice(std::slice::from_raw_parts(data, len as usize));
                }
                let _ = buffer.Unlock();
            }
        }
    }
    Some(pcm)
}

fn choose_pcm(reader: &IMFSourceReader, stream: u32) -> windows::core::Result<()> {
    // SAFETY: COM calls with checked results.
    unsafe {
        let _ = reader.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false);
        reader.SetStreamSelection(stream, true)?;
        let pcm = MFCreateMediaType()?;
        pcm.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
        pcm.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_PCM)?;
        pcm.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
        pcm.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, 48_000)?;
        pcm.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, 2)?;
        reader.SetCurrentMediaType(stream, None, &pcm)
    }
}

#[derive(Debug, Clone)]
pub struct AudioTrackInfo {
    pub track_idx: usize,
    pub label: String,
    pub peaks: Vec<f32>,
}

pub(super) struct PreloadedAudioTrack {
    pub(super) info: AudioTrackInfo,
    pub(super) pcm: Vec<u8>,
}

/// How loud each of `buckets` equal parts is at most. Looks at 64 samples per
/// part, which is plenty for a picture.
fn waveform(pcm: &[u8], buckets: usize) -> Vec<f32> {
    let frames = pcm.as_chunks::<4>().0;
    (0..buckets)
        .map(|i| {
            let part = &frames[i * frames.len() / buckets..(i + 1) * frames.len() / buckets];
            let loud = |f: &[u8; 4]| [[f[0], f[1]], [f[2], f[3]]].map(|b| i16::from_le_bytes(b).unsigned_abs()).into_iter().max();
            let peak = part.iter().step_by((part.len() / 64).max(1)).filter_map(loud).max().unwrap_or(0);
            (f32::from(peak) / 32_768.0).clamp(0.05, 1.0)
        })
        .collect()
}

/// A track to decode: its place among the clip's, its stream, its name.
pub(super) struct TrackSpec {
    place: usize,
    stream: u32,
    label: String,
}

/// The sound of a clip up to `until_secs`: the game track when there is one,
/// otherwise the first. 48 kHz stereo 16 bit. Used to make sound markers.
pub fn decode_pcm_to(path: &Path, until_secs: f32) -> Option<Vec<u8>> {
    let cancel = AtomicBool::new(false);
    let specs = probe_audio_track_specs(path, &cancel);
    let spec = specs.iter().find(|s| s.label.to_ascii_lowercase().contains("game")).or(specs.first())?;
    let pcm = decode_stream(path, spec.stream, Part::To(until_secs), false, &cancel)?;
    (!pcm.is_empty()).then_some(pcm)
}

/// Every track of a clip by name, decoded.
pub fn decode_audio_tracks_for_export(path: &Path, about_secs: f32) -> Vec<(String, Vec<u8>)> {
    let cancel = AtomicBool::new(false);
    let specs = probe_audio_track_specs(path, &cancel);
    let tracks = decode_audio_tracks(path, &specs, Part::All(about_secs), false, &cancel);
    tracks.into_iter().map(|t| (t.info.label, t.pcm)).collect()
}

/// The tracks to play. A clip with several has their mix as the first one,
/// for other players; that is left out.
pub(super) fn probe_audio_track_specs(path: &Path, cancel: &AtomicBool) -> Vec<TrackSpec> {
    if cancel.load(Ordering::Acquire) {
        return Vec::new();
    }
    let names = crate::remuxer::probe_mp4_audio_track_names(path);
    let mut streams = {
        let Ok(_mf) = MediaFoundation::start() else { return Vec::new() };
        let Ok(reader) = open_reader(path, None) else { return Vec::new() };
        let is_sound = |i: &u32| {
            // SAFETY: plain calls.
            unsafe { reader.GetNativeMediaType(*i, 0).and_then(|t| t.GetMajorType()) }.is_ok_and(|t| t == MFMediaType_Audio)
        };
        (0..8).filter(is_sound).collect::<Vec<u32>>()
    };
    // Media Foundation lists the sound of an MP4 last to first, that of an
    // MKV in order.
    if !crate::remuxer::is_mkv(path) {
        streams.reverse();
    }
    let has_mix = names.len() >= 2 && streams.len() >= 2 && crate::remuxer::is_mix_track_name(&names[0]);
    let skip = usize::from(has_mix);
    let only = streams.len() == skip + 1;
    let tracks = streams.into_iter().skip(skip).enumerate();
    tracks.map(|(place, stream)| TrackSpec { place, stream, label: label(names.get(place + skip), place, only) }).collect()
}

/// What to call a track: its name in the file, if that says something.
fn label(name: Option<&String>, place: usize, only: bool) -> String {
    match name.map(|n| n.trim()) {
        Some(name) if !name.is_empty() && !["Rewarp Audio", "Rewind Audio"].iter().any(|n| name.eq_ignore_ascii_case(n)) => name.to_owned(),
        _ if only => "Audio".to_owned(),
        _ => ["Game Audio", "Mic"].get(place).map_or_else(|| format!("Audio {}", place + 1), |n| (*n).to_owned()),
    }
}

/// Decodes tracks: all at once, or `gently` one after the other on this thread.
pub(super) fn decode_audio_tracks(
    path: &Path,
    specs: &[TrackSpec],
    part: Part,
    gently: bool,
    cancel: &AtomicBool,
) -> Vec<PreloadedAudioTrack> {
    let decode = |spec: &TrackSpec| {
        let _mf = MediaFoundation::start().ok()?;
        let pcm = decode_stream(path, spec.stream, part, gently, cancel)?;
        if cancel.load(Ordering::Acquire) {
            return None;
        }
        let info = AudioTrackInfo { track_idx: spec.place, label: spec.label.clone(), peaks: waveform(&pcm, 128) };
        Some(PreloadedAudioTrack { info, pcm })
    };
    if gently {
        return specs.iter().filter_map(decode).collect();
    }
    thread::scope(|scope| {
        let threads: Vec<_> = specs
            .iter()
            .map(|spec| {
                scope.spawn(|| {
                    crate::win_ffi::lower_thread_priority();
                    decode(spec)
                })
            })
            .collect();
        threads.into_iter().filter_map(|t| t.join().ok()?).collect()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tracks_get_names_people_know() {
        let own = |n: &str| Some(n.to_owned());
        assert_eq!(label(own(" Discord ").as_ref(), 2, false), "Discord");
        assert_eq!(label(own("Rewarp Audio").as_ref(), 0, true), "Audio");
        assert_eq!(label(own("Rewind Audio").as_ref(), 1, false), "Mic");
        assert_eq!(label(None, 0, false), "Game Audio");
        assert_eq!(label(None, 3, false), "Audio 4");
    }

    #[test]
    fn the_waveform_follows_the_sound() {
        let quiet = [0_u8; 4 * 1000];
        let loud: Vec<u8> = [0_u8, 64].repeat(2000);
        let peaks = waveform(&[&quiet[..], &loud[..]].concat(), 4);
        assert_eq!(peaks, [0.05, 0.05, 0.5, 0.5]);
        assert_eq!(waveform(&[], 3), [0.05; 3]);
    }
}
