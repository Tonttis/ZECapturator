//! Writes captured packets to a new MP4: H.264/HEVC/AV1 video copied as is, audio mixed and
//! encoded. Reads and writes piece by piece, so a recording may be larger than memory. Must
//! not re-encode video or overwrite an existing clip.

use std::fs::File;
use std::io::{BufWriter, Seek, Write};
use std::path::Path;

use crate::config::VideoCodec;
use crate::ring_buffer::{EncodedPacket, PacketTrack};

use super::mp4_boxes::{
    begin_mp4, build_aac_stsd, build_moov, build_pcm_sowt_stsd, build_video_stsd, finish_mdat, write_box, Kind, Track,
};
use super::pcm::video_timeline_span;
use super::sound::{Sound, SoundFormat};
use super::video_nals::{stored_sample, ParamSets};
use super::{MuxedSample, TmpFile};

struct AudioTrack {
    name: &'static str,
    is_mix: bool,
    samples: Vec<MuxedSample>,
    ticks: u64,
    stsd: Vec<u8>,
}

pub fn mux_packets_to_mp4(
    path: &Path,
    packets: &[EncodedPacket],
    width: u32,
    height: u32,
    _fps: u32,
    codec: VideoCodec,
    separate_audio_tracks: bool,
) -> Result<(), String> {
    let mut video: Vec<&EncodedPacket> = packets.iter().filter(|p| p.track == PacketTrack::Video).collect();
    if video.is_empty() {
        return Err("No video packets in snapshot".to_owned());
    }
    video.sort_by_key(|p| p.pts_100ns);
    let (v_start, total_frames) = video_timeline_span(&video);

    let tmp = TmpFile::new(path.with_extension("mp4.tmp"));
    let mut f = BufWriter::with_capacity(1 << 20, File::create(&tmp.path).map_err(|e| format!("create tmp mp4: {e}"))?);
    let mdat_pos = begin_mp4(&mut f)?;

    let mut at = f.stream_position().map_err(|e| e.to_string())?;
    let mut put = |f: &mut BufWriter<File>, data: &[u8], ticks: u32, key: bool| -> Result<MuxedSample, String> {
        f.write_all(data).map_err(|e| format!("write mp4: {e}"))?;
        let sample = MuxedSample { offset: at, size: data.len() as u32, duration_ticks: ticks, cts_offset: 0, is_sync: key };
        at += data.len() as u64;
        Ok(sample)
    };

    const TIMESCALE: u32 = 90_000;
    let mut params = ParamSets::default();
    let mut samples = Vec::with_capacity(video.len());
    let mut done_ticks = 0_u64;
    for (i, p) in video.iter().enumerate() {
        let end = match video.get(i + 1) {
            Some(next) => next.pts_100ns - v_start,
            None => p.pts_100ns - v_start + p.duration_100ns.max(50_000),
        };
        let end_ticks = ((end.max(0) as u128 * u128::from(TIMESCALE) + 5_000_000) / 10_000_000) as u64;
        let ticks = end_ticks.saturating_sub(done_ticks).clamp(1, u64::from(u32::MAX)) as u32;
        let (data, key) = stored_sample(&mut params, codec, &p.data.read()?);
        if !data.is_empty() {
            done_ticks += u64::from(ticks);
            samples.push(put(&mut f, &data, ticks, p.is_idr_keyframe || key)?);
        }
    }
    if samples.is_empty() {
        return Err("Video packets produced zero MP4 samples".to_owned());
    }

    let mut sound = Sound::new(packets, v_start, total_frames);
    let mut audio: Vec<AudioTrack> = Vec::new();
    for track in sound.tracks(separate_audio_tracks) {
        let mut samples = Vec::new();
        let mut ticks = 0_u64;
        let format = sound.encode(&track, |data, len| {
            samples.push(put(&mut f, data, len, true)?);
            ticks += u64::from(len);
            Ok(())
        })?;
        if !samples.is_empty() {
            let stsd = match format {
                SoundFormat::Aac(asc) => build_aac_stsd(&asc),
                SoundFormat::Pcm => build_pcm_sowt_stsd(),
            };
            audio.push(AudioTrack { name: track.name, is_mix: track.is_mix, samples, ticks, stsd });
        }
    }
    finish_mdat(&mut f, mdat_pos)?;

    let stsd = build_video_stsd(codec, width, height, &params);
    let kind = Kind::Video { width, height };
    let mut tracks = vec![Track { kind, timescale: TIMESCALE, ticks: done_ticks, stsd: &stsd, samples: &samples }];
    tracks.extend(audio.iter().map(|t| {
        let kind = Kind::Sound { name: t.name, on: t.is_mix };
        Track { kind, timescale: 48_000, ticks: t.ticks, stsd: &t.stsd, samples: &t.samples }
    }));
    let moov = build_moov(&tracks, false);
    write_box(&mut f, *b"moov", &moov).map_err(|e| format!("write moov: {e}"))?;
    f.flush().map_err(|e| e.to_string())?;
    // On disk for real before the recording it came from is removed.
    f.get_ref().sync_all().map_err(|e| format!("write mp4: {e}"))?;
    drop(f);
    tmp.finish(path)
}
