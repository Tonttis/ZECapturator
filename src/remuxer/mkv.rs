//! Writes captured packets to a new MKV, with the EBML helpers it needs. Works through them one
//! at a time, so a recording may be larger than memory. Must not re-encode video or overwrite
//! an existing clip.

use std::fs::File;
use std::io::{BufWriter, Seek, SeekFrom, Write};
use std::path::Path;

use crate::config::VideoCodec;
use crate::ring_buffer::{EncodedPacket, PacketTrack};

use super::mp4_boxes::video_config_box;
use super::pcm::video_timeline_span;
use super::sound::{Sound, SoundFormat};
use super::video_nals::{stored_sample, ParamSets};
use super::TmpFile;

/// Times are stored in steps of 0.1 ms.
const TICK_NS: u64 = 100_000;
/// A block states its time as 16 bits from its cluster: at most 3.2 s.
const CLUSTER_TICKS: i64 = 20_000;

struct AudioTrack {
    name: &'static str,
    is_mix: bool,
    format: SoundFormat,
    /// Start in ticks and the packet.
    packets: Vec<(i64, Vec<u8>)>,
}

pub(super) fn mux_packets_to_mkv(
    path: &Path,
    packets: &[EncodedPacket],
    width: u32,
    height: u32,
    fps: u32,
    codec: VideoCodec,
    separate_audio_tracks: bool,
) -> Result<(), String> {
    let mut video: Vec<&EncodedPacket> = packets.iter().filter(|p| p.track == PacketTrack::Video).collect();
    if video.is_empty() {
        return Err("No video packets in snapshot".to_owned());
    }
    video.sort_by_key(|p| p.pts_100ns);
    let (v_start, total_frames) = video_timeline_span(&video);
    let v_end = video.iter().map(|p| p.pts_100ns + p.duration_100ns).max().unwrap_or(v_start);
    let duration_ticks = (v_end - v_start).max(10_000) as f64 / 1_000.0;

    // The first packet is a keyframe; it carries what the header needs.
    // Lengths in front of each NAL and the parameter sets in CodecPrivate, as
    // Matroska requires.
    let mut params = ParamSets::default();
    let _ = stored_sample(&mut params, codec, &video[0].data.read()?);

    let mut sound = Sound::new(packets, v_start, total_frames);
    let mut audio = Vec::new();
    for track in sound.tracks(separate_audio_tracks) {
        let mut packets = Vec::new();
        let mut at = 0_u64;
        let format = sound.encode(&track, |data, len| {
            packets.push(((at * 10_000 / 48_000) as i64, data.to_vec()));
            at += u64::from(len);
            Ok(())
        })?;
        if !packets.is_empty() {
            audio.push(AudioTrack { name: track.name, is_mix: track.is_mix, format, packets });
        }
    }

    let mut ebml = Vec::new();
    ebml_uint(&mut ebml, 0x4286, 1);
    ebml_uint(&mut ebml, 0x42F7, 1);
    ebml_uint(&mut ebml, 0x42F2, 4);
    ebml_uint(&mut ebml, 0x42F3, 8);
    ebml_str(&mut ebml, 0x4282, b"matroska");
    ebml_uint(&mut ebml, 0x4287, 4);
    ebml_uint(&mut ebml, 0x4285, 2);

    let mut info = Vec::new();
    ebml_uint(&mut info, 0x2AD7B1, TICK_NS);
    ebml_str(&mut info, 0x4D80, b"Rewarp Lossless Remuxer");
    ebml_str(&mut info, 0x5741, b"Rewarp");
    ebml_f64(&mut info, 0x4489, duration_ticks);

    let mut tracks = Vec::new();
    let codec_id = match codec {
        VideoCodec::Hevc => b"V_MPEGH/ISO/HEVC".as_slice(),
        VideoCodec::Av1 => b"V_AV1".as_slice(),
        VideoCodec::H264 => b"V_MPEG4/ISO/AVC".as_slice(),
    };
    let mut entry = Vec::new();
    ebml_uint(&mut entry, 0xD7, 1);
    ebml_uint(&mut entry, 0x73C5, 1);
    ebml_uint(&mut entry, 0x83, 1);
    ebml_str(&mut entry, 0x86, codec_id);
    ebml_bin(&mut entry, 0x63A2, &video_config_box(codec, &params)[8..]);
    ebml_uint(&mut entry, 0x23E383, u64::from(1_000_000_000 / fps.max(1)));
    let mut size = Vec::new();
    ebml_uint(&mut size, 0xB0, u64::from(width));
    ebml_uint(&mut size, 0xBA, u64::from(height));
    ebml_master(&mut entry, 0xE0, &size);
    ebml_master(&mut tracks, 0xAE, &entry);
    for (i, t) in audio.iter().enumerate() {
        ebml_master(&mut tracks, 0xAE, &audio_entry(i as u64 + 2, t));
    }

    let tmp = TmpFile::new(path.with_extension("mkv.tmp"));
    let mut f = BufWriter::with_capacity(1 << 20, File::create(&tmp.path).map_err(|e| format!("create mkv: {e}"))?);
    let write = |e: std::io::Error| format!("write mkv: {e}");
    let mut head = Vec::new();
    ebml_master(&mut head, 0x1A45DFA3, &ebml);
    ebml_id(&mut head, 0x18538067);
    let size_at = head.len() as u64;
    // "Size unknown" until the end is known: a cut-off file still plays.
    head.extend_from_slice(&[0x01, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF]);
    let body_at = head.len() as u64;
    ebml_master(&mut head, 0x1549A966, &info);
    ebml_master(&mut head, 0x1654AE6B, &tracks);
    f.write_all(&head).map_err(write)?;

    let mut params = ParamSets::default();
    let mut next_audio = vec![0_usize; audio.len()];
    let mut cluster: Vec<u8> = Vec::new();
    let mut cluster_start: Option<i64> = None;
    let mut put = |f: &mut BufWriter<File>, at: i64, track: u8, key: bool, data: &[u8]| -> Result<(), String> {
        let start = match cluster_start {
            Some(s) if at - s <= CLUSTER_TICKS => s,
            _ => {
                if !cluster.is_empty() {
                    let mut out = Vec::with_capacity(cluster.len() + 12);
                    ebml_master(&mut out, 0x1F43B675, &cluster);
                    f.write_all(&out).map_err(write)?;
                    cluster.clear();
                }
                ebml_uint(&mut cluster, 0xE7, at.max(0) as u64);
                cluster_start = Some(at);
                at
            }
        };
        let rel = (at - start).clamp(i64::from(i16::MIN), i64::from(i16::MAX)) as i16;
        ebml_id(&mut cluster, 0xA3);
        ebml_vint_size(&mut cluster, data.len() + 4);
        cluster.push(0x80 | track);
        cluster.extend_from_slice(&rel.to_be_bytes());
        cluster.push(if key { 0x80 } else { 0 });
        cluster.extend_from_slice(data);
        Ok(())
    };
    let mut put_audio_until = |f: &mut BufWriter<File>, until: i64, put: &mut dyn FnMut(&mut BufWriter<File>, i64, u8, bool, &[u8]) -> Result<(), String>| {
        loop {
            // The earliest waiting packet of any track.
            let first = audio
                .iter()
                .zip(&next_audio)
                .enumerate()
                .filter_map(|(i, (t, &n))| t.packets.get(n).map(|p| (p.0, i)))
                .filter(|&(at, _)| at < until)
                .min();
            let Some((at, i)) = first else { return Ok::<(), String>(()) };
            put(f, at, i as u8 + 2, true, &audio[i].packets[next_audio[i]].1)?;
            next_audio[i] += 1;
        }
    };
    for p in &video {
        let (data, key) = stored_sample(&mut params, codec, &p.data.read()?);
        if data.is_empty() {
            continue;
        }
        let at = (p.pts_100ns - v_start).max(0) / 1_000;
        put_audio_until(&mut f, at, &mut put)?;
        put(&mut f, at, 1, p.is_idr_keyframe || key, &data)?;
    }
    put_audio_until(&mut f, i64::MAX, &mut put)?;
    let mut out = Vec::with_capacity(cluster.len() + 12);
    ebml_master(&mut out, 0x1F43B675, &cluster);
    f.write_all(&out).map_err(write)?;

    let end = f.stream_position().map_err(write)?;
    f.seek(SeekFrom::Start(size_at)).map_err(write)?;
    f.write_all(&(0x0100_0000_0000_0000_u64 | (end - body_at)).to_be_bytes()).map_err(write)?;
    f.flush().map_err(write)?;
    f.get_ref().sync_all().map_err(write)?;
    drop(f);
    tmp.finish(path)
}

fn audio_entry(num: u64, t: &AudioTrack) -> Vec<u8> {
    let mut e = Vec::new();
    ebml_uint(&mut e, 0xD7, num);
    ebml_uint(&mut e, 0x73C5, num);
    ebml_uint(&mut e, 0x83, 2);
    // Players pick the mix.
    ebml_uint(&mut e, 0x88, u64::from(t.is_mix));
    ebml_str(&mut e, 0x536E, t.name.as_bytes());
    let mut set = Vec::new();
    ebml_f64(&mut set, 0xB5, 48_000.0);
    ebml_uint(&mut set, 0x9F, 2);
    ebml_uint(&mut set, 0x6264, 16);
    match &t.format {
        SoundFormat::Aac(asc) => {
            ebml_str(&mut e, 0x86, b"A_AAC");
            ebml_bin(&mut e, 0x63A2, asc);
            ebml_uint(&mut e, 0x23E383, 1024 * 1_000_000_000 / 48_000);
        }
        SoundFormat::Pcm => ebml_str(&mut e, 0x86, b"A_PCM/INT/LIT"),
    }
    ebml_master(&mut e, 0xE1, &set);
    e
}

fn ebml_id(buf: &mut Vec<u8>, id: u32) {
    let bytes = id.to_be_bytes();
    let start = bytes.iter().position(|&b| b != 0).unwrap_or(3);
    buf.extend_from_slice(&bytes[start..]);
}

fn ebml_vint_size(buf: &mut Vec<u8>, len: usize) {
    let v = len as u64;
    if v < 127 {
        buf.push(0x80 | v as u8);
    } else if v < 16383 {
        buf.extend_from_slice(&(0x4000_u16 | v as u16).to_be_bytes());
    } else if v < 2_097_151 {
        let bytes = (0x20_0000_u32 | v as u32).to_be_bytes();
        buf.extend_from_slice(&bytes[1..]);
    } else if v < 268_435_455 {
        buf.extend_from_slice(&(0x1000_0000_u32 | v as u32).to_be_bytes());
    } else {
        buf.extend_from_slice(&(0x0100_0000_0000_0000_u64 | v).to_be_bytes());
    }
}

fn ebml_master(buf: &mut Vec<u8>, id: u32, body: &[u8]) {
    ebml_id(buf, id);
    ebml_vint_size(buf, body.len());
    buf.extend_from_slice(body);
}

fn ebml_bin(buf: &mut Vec<u8>, id: u32, body: &[u8]) {
    ebml_master(buf, id, body);
}

fn ebml_str(buf: &mut Vec<u8>, id: u32, s: &[u8]) {
    ebml_master(buf, id, s);
}

fn ebml_uint(buf: &mut Vec<u8>, id: u32, val: u64) {
    let bytes = val.to_be_bytes();
    let first = bytes.iter().position(|&b| b != 0).unwrap_or(7);
    ebml_master(buf, id, &bytes[first..]);
}

fn ebml_f64(buf: &mut Vec<u8>, id: u32, val: f64) {
    ebml_master(buf, id, &val.to_be_bytes());
}
