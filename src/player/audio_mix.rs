//! Mixes decoded tracks into the chunks sent to the speakers: volumes, mutes, short gain
//! ramps and the soft limiter. Must not jump a gain mid-waveform or hard-clip, and must not
//! do I/O.

use super::audio_decode::PreloadedAudioTrack;

#[allow(clippy::too_many_arguments)]
/// Gentle limiter: untouched below ~-3 dBFS, then a smooth curve that
/// approaches full scale instead of hard-clipping (which sounds harsh when
/// game audio and the mic peak together).
#[inline]
pub(crate) fn soft_limit(x: f32) -> f32 {
    const KNEE: f32 = 23_000.0;
    const FULL: f32 = 32_767.0;
    let a = x.abs();
    if a <= KNEE {
        return x;
    }
    let over = (a - KNEE) / (FULL - KNEE);
    (KNEE + (FULL - KNEE) * (over / (1.0 + over))).copysign(x)
}

/// Applies a gain that moves from `from` to `to` across the chunk.
pub(super) fn ramp_gain(pcm: &mut [u8], from: f32, to: f32) {
    let frames = (pcm.len() / 4).max(1) as f32;
    for (i, frame) in pcm.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let g = from + (to - from) * (i as f32 / frames);
        let l = i16::from_le_bytes([frame[0], frame[1]]) as f32 * g;
        let r = i16::from_le_bytes([frame[2], frame[3]]) as f32 * g;
        frame[..2].copy_from_slice(&(l as i16).to_le_bytes());
        frame[2..].copy_from_slice(&(r as i16).to_le_bytes());
    }
}

/// Mixes the tracks for `start_byte..end_byte` (48 kHz stereo s16).
/// Every gain change (master volume, mute, a track's volume or mute) is
/// ramped across the chunk from the value used for the previous chunk, so
/// changes never jump mid-waveform and pop. `prev_master` and `prev_tracks`
/// carry those values from call to call.
#[allow(clippy::too_many_arguments)]
pub(super) fn mix_tracks_slice(
    tracks: &[PreloadedAudioTrack],
    muted_tracks: &[usize],
    track_volumes: &[(usize, f32)],
    audio_mute_ranges: &[(usize, f32, f32)],
    start_byte: usize,
    end_byte: usize,
    master_gain: f32,
    prev_master: &mut f32,
    prev_tracks: &mut Vec<(usize, f32)>,
    accum: &mut [i32],
) -> Vec<u8> {
    let byte_len = end_byte.saturating_sub(start_byte) & !3;
    let master_from = *prev_master;
    *prev_master = master_gain;
    if byte_len == 0 || tracks.is_empty() || (master_gain <= 0.001 && master_from <= 0.001) {
        return vec![0_u8; byte_len];
    }
    // Gain changes ramp over 20 ms only (a quick, click-free fade), then hold:
    // mute, unmute and volume changes feel instant, not like a fade.
    const RAMP_FRAMES: f32 = 960.0;
    let ramp = |fi: usize| (fi as f32 / RAMP_FRAMES).min(1.0);
    let sample_count = byte_len / 2;
    let acc = &mut accum[..sample_count];
    acc.fill(0);
    let chunk_start_sec = (start_byte as f32) / (48_000.0 * 4.0);
    for tr in tracks {
        let idx = tr.info.track_idx;
        let target = if muted_tracks.contains(&idx) {
            0.0
        } else {
            track_volumes.iter().find(|&&(i, _)| i == idx).map(|&(_, v)| v.clamp(0.0, 2.0)).unwrap_or(1.0)
        };
        let from = match prev_tracks.iter_mut().find(|(i, _)| *i == idx) {
            Some(slot) => std::mem::replace(&mut slot.1, target),
            None => {
                prev_tracks.push((idx, target));
                target
            }
        };
        if (target <= 0.001 && from <= 0.001) || tr.pcm.is_empty() || start_byte >= tr.pcm.len() {
            continue;
        }
        let avail_frames = ((tr.pcm.len() - start_byte).min(byte_len) & !3) / 4;
        let has_mute_win = audio_mute_ranges.iter().any(|&(ti, _, _)| ti == idx);
        let pcm = &tr.pcm[start_byte..];
        for fi in 0..avail_frames {
            if has_mute_win {
                let t = chunk_start_sec + (fi as f32 / 48_000.0);
                if audio_mute_ranges.iter().any(|&(ti, ms, me)| ti == idx && t >= ms.min(me) && t < ms.max(me)) {
                    continue;
                }
            }
            let v = from + (target - from) * ramp(fi);
            let o = fi * 4;
            let l = i16::from_le_bytes([pcm[o], pcm[o + 1]]) as f32 * v;
            let r = i16::from_le_bytes([pcm[o + 2], pcm[o + 3]]) as f32 * v;
            acc[fi * 2] += l as i32;
            acc[fi * 2 + 1] += r as i32;
        }
    }
    let mut out = vec![0_u8; byte_len];
    for (fi, frame) in out.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let g = master_from + (master_gain - master_from) * ramp(fi);
        let l = soft_limit(acc[fi * 2] as f32 * g) as i16;
        let r = soft_limit(acc[fi * 2 + 1] as f32 * g) as i16;
        frame[..2].copy_from_slice(&l.to_le_bytes());
        frame[2..].copy_from_slice(&r.to_le_bytes());
    }
    out
}

#[cfg(test)]
mod audio_mix_tests {
    use super::super::audio_decode::AudioTrackInfo;
    use super::*;

    fn tone(frames: usize, amp: i16) -> Vec<u8> {
        let mut v = Vec::with_capacity(frames * 4);
        for i in 0..frames {
            let s = ((i as f32 * 0.05).sin() * amp as f32) as i16;
            v.extend_from_slice(&s.to_le_bytes());
            v.extend_from_slice(&s.to_le_bytes());
        }
        v
    }

    fn samples(b: &[u8]) -> Vec<i16> {
        b.as_chunks::<2>().0.iter().map(|p| i16::from_le_bytes(*p)).collect()
    }

    #[test]
    fn limiter_is_smooth_and_never_overflows() {
        assert_eq!(soft_limit(1000.0), 1000.0);
        assert!(soft_limit(80_000.0) <= 32_767.0);
        assert!(soft_limit(-80_000.0) >= -32_768.0);
        let mut prev = 0.0;
        for x in (0..100_000).step_by(500) {
            let y = soft_limit(x as f32);
            assert!(y >= prev, "limiter must not fold back");
            prev = y;
        }
    }

    #[test]
    fn mute_ramps_instead_of_jumping() {
        let track = PreloadedAudioTrack {
            info: AudioTrackInfo { track_idx: 0, label: "Game".into(), peaks: vec![] },
            pcm: tone(4_800, 20_000),
        };
        let mut acc = vec![0_i32; 8192];
        let (mut g, mut tv) = (1.0_f32, Vec::new());
        // Settle at full volume, then mute: the next chunk must fade out.
        let _ = mix_tracks_slice(std::slice::from_ref(&track), &[], &[], &[], 0, 7680, 1.0, &mut g, &mut tv, &mut acc);
        let out = samples(&mix_tracks_slice(std::slice::from_ref(&track), &[], &[], &[], 7680, 15_360, 0.0, &mut g, &mut tv, &mut acc));
        let max_step = out.windows(2).map(|w| (w[1] as i32 - w[0] as i32).abs()).max().unwrap();
        assert!(max_step < 2_000, "jump of {max_step} would click");
        assert!(out[out.len() - 2].abs() < 300, "should end near silence");
        // Two loud tracks together are limited, not clipped flat.
        let both = [
            PreloadedAudioTrack { info: AudioTrackInfo { track_idx: 0, label: "a".into(), peaks: vec![] }, pcm: tone(1_920, 30_000) },
            PreloadedAudioTrack { info: AudioTrackInfo { track_idx: 1, label: "b".into(), peaks: vec![] }, pcm: tone(1_920, 30_000) },
        ];
        let (mut g2, mut tv2) = (1.0_f32, vec![(0, 1.0), (1, 1.0)]);
        let loud = samples(&mix_tracks_slice(&both, &[], &[], &[], 0, 7680, 1.0, &mut g2, &mut tv2, &mut acc));
        let flat = loud.windows(2).filter(|w| w[0] == w[1] && w[0].abs() >= 32_700).count();
        assert!(flat < 4, "{flat} flat-topped samples (hard clipping)");
    }
}
