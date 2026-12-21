//! Unit tests for MP4 writing and parsing.

use crate::config::VideoCodec;
use crate::ring_buffer::{EncodedPacket, PacketTrack};

use super::mp4_boxes::{build_video_stsd, ensure_video_stsd_pasp};
use super::video_nals::ParamSets;
use super::mp4_mux::mux_packets_to_mp4;
use super::mp4_parse::{be_u32, probe_mp4_metadata};

#[test]
fn ensure_video_stsd_pasp_injects_only_when_missing() {
    let with_pasp = build_video_stsd(VideoCodec::Av1, 1920, 1080, &ParamSets::default());
    assert_eq!(ensure_video_stsd_pasp(&with_pasp), with_pasp);

    // Build an stsd without the trailing 16-byte pasp box.
    let mut without_pasp = with_pasp[..with_pasp.len() - 16].to_vec();
    let stsd_sz = (be_u32(&without_pasp, 0) - 16).to_be_bytes();
    let entry_sz = (be_u32(&without_pasp, 16) - 16).to_be_bytes();
    without_pasp[0..4].copy_from_slice(&stsd_sz);
    without_pasp[16..20].copy_from_slice(&entry_sz);

    let fixed = ensure_video_stsd_pasp(&without_pasp);
    assert_eq!(fixed, with_pasp);
}

#[test]
fn remux_120fps_cfr_timestamps_produce_exact_750_tick_stts() {
    let mut pkts = Vec::with_capacity(120);
    for i in 0..120_i64 {
        let pts = ((i as i128 * 10_000_000) / 120) as i64;
        pkts.push(EncodedPacket {
            track: PacketTrack::Video,
            pts_100ns: pts,
            dts_100ns: pts,
            duration_100ns: 83_333,
            is_idr_keyframe: i == 0,
            data: vec![0, 0, 0, 1, 0x65, 0x88].into(),
        });
    }
    let dir = std::env::temp_dir().join(format!(
        "rewarp_remux_120_test_{}",
        std::process::id()
    ));
    let _ = std::fs::create_dir_all(&dir);
    let out = dir.join("cfr120.mp4");
    mux_packets_to_mp4(&out, &pkts, 1920, 1080, 120, VideoCodec::H264, false)
        .expect("mux_packets_to_mp4");
    let meta = probe_mp4_metadata(&out).expect("probe_mp4_metadata");
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(meta.fps, 120);
    assert!((meta.duration_secs - 1.0).abs() < 0.002, "dur={}", meta.duration_secs);
}

/// The edit path refuses to write when the disk is nearly full; without room
/// these tests cannot run, and a full disk is not what they check.
fn temp_has_room() -> bool {
    let dir = std::env::temp_dir();
    let free = crate::library::free_disk_space_bytes(&dir).unwrap_or(0);
    if free < 600 * 1024 * 1024 {
        eprintln!("skipped: the temp volume has {} MB free, less than the room the edit path needs", free / 1_000_000);
        return false;
    }
    true
}

/// A clip with one audio track must keep a volume change when it is saved.
#[test]
fn volume_change_reaches_single_track_clips() {
    if !temp_has_room() {
        return;
    }
    let mut pkts = Vec::new();
    for i in 0..60_i64 {
        let pts = i * 10_000_000 / 30;
        pkts.push(EncodedPacket {
            track: PacketTrack::Video,
            pts_100ns: pts,
            dts_100ns: pts,
            duration_100ns: 333_333,
            is_idr_keyframe: i % 15 == 0,
            data: vec![0, 0, 0, 1, 0x65, 0x88].into(),
        });
    }
    // Two seconds of a 440 Hz tone in 10 ms packets.
    for i in 0..200_i64 {
        let mut pcm = Vec::with_capacity(1920);
        for n in 0..480 {
            let t = (i * 480 + n) as f32 / 48_000.0;
            let s = ((t * 440.0 * std::f32::consts::TAU).sin() * 12_000.0) as i16;
            pcm.extend_from_slice(&s.to_le_bytes());
            pcm.extend_from_slice(&s.to_le_bytes());
        }
        pkts.push(EncodedPacket {
            track: PacketTrack::GameAudio,
            pts_100ns: i * 100_000,
            dts_100ns: i * 100_000,
            duration_100ns: 100_000,
            is_idr_keyframe: true,
            data: pcm.into(),
        });
    }
    let dir = std::env::temp_dir().join(format!("rewarp_volume_test_{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let (src, dst) = (dir.join("in.mp4"), dir.join("out.mp4"));
    mux_packets_to_mp4(&src, &pkts, 1280, 720, 30, VideoCodec::H264, false).expect("mux");
    let loudness = |p: &std::path::Path| {
        let tracks = crate::player::decode_audio_tracks_for_export(p, 2.0);
        assert_eq!(tracks.len(), 1);
        let sum: f64 = tracks[0].1.as_chunks::<2>().0.iter().map(|b| f64::from(i16::from_le_bytes(*b)).powi(2)).sum();
        (sum / (tracks[0].1.len() as f64 / 2.0)).sqrt()
    };
    let before = loudness(&src);
    let spec = super::ClipEditSpec {
        start_secs: 0.0,
        end_secs: 2.0,
        cut_ranges: &[],
        muted_audio_tracks: &[],
        audio_mute_ranges: &[],
        track_volumes: &[(0, 0.5)],
        cancel: None,
    };
    super::edit_mp4_lossless(&src, &dst, &spec).expect("edit");
    let after = loudness(&dst);
    let _ = std::fs::remove_dir_all(&dir);
    assert!(before > 1000.0, "source is silent: {before}");
    assert!((after / before - 0.5).abs() < 0.08, "before {before}, after {after}");
}

/// Rewrites a real clip as MKV and plays it back through Media Foundation:
/// `REWARP_TEST_CLIP=<mp4> cargo test --lib mkv_round_trip -- --ignored --nocapture`
#[test]
#[ignore]
fn mkv_round_trip() {
    use super::mp4_boxes::video_config_box;
    use super::mp4_parse::{iter_boxes, read_movie};
    let Ok(path) = std::env::var("REWARP_TEST_CLIP") else { return };
    let path = std::path::Path::new(&path);
    let tracks = read_movie(path).expect("parse").tracks;
    let vid = tracks.iter().find(|t| t.is_video).expect("video");
    let meta = probe_mp4_metadata(path).expect("probe");
    // stsd: box header, version/flags and count, then the sample entry.
    let entry = iter_boxes(&vid.stsd_box)[0].1;
    let (tag, body) = iter_boxes(&entry[8..])[0];
    assert_eq!(&tag, b"hvc1", "use an HEVC clip");
    let hvcc = iter_boxes(&body[78..]).into_iter().find(|(t, _)| t == b"hvcC").expect("hvcC").1;
    let mut head = Vec::new();
    let mut at = 23;
    for _ in 0..hvcc[22] {
        let len = usize::from(u16::from_be_bytes([hvcc[at + 3], hvcc[at + 4]]));
        head.extend_from_slice(&[0, 0, 0, 1]);
        head.extend_from_slice(&hvcc[at + 5..at + 5 + len]);
        at += 5 + len;
    }
    let file = std::fs::read(path).expect("read");
    let mut ticks = 0_i64;
    let mut pkts = Vec::new();
    for (i, s) in vid.samples.iter().enumerate() {
        let mut data = if i == 0 { head.clone() } else { Vec::new() };
        let sample = &file[s.offset as usize..s.offset as usize + s.size as usize];
        let mut p = 0;
        while p + 4 <= sample.len() {
            let len = be_u32(sample, p) as usize;
            data.extend_from_slice(&[0, 0, 0, 1]);
            data.extend_from_slice(&sample[p + 4..p + 4 + len]);
            p += 4 + len;
        }
        let pts = ticks * 10_000_000 / i64::from(vid.timescale);
        ticks += i64::from(s.duration_ticks);
        pkts.push(EncodedPacket {
            track: PacketTrack::Video,
            pts_100ns: pts,
            dts_100ns: pts,
            duration_100ns: 166_667,
            is_idr_keyframe: s.is_sync,
            data: data.into(),
        });
    }
    let mut params = ParamSets::default();
    params.convert(VideoCodec::Hevc, &pkts[0].data.read().unwrap());
    assert_eq!(&video_config_box(VideoCodec::Hevc, &params)[8 + 22..], &hvcc[22..]);
    let dir = std::env::temp_dir().join(format!("rewarp_mkv_test_{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let out = dir.join("t.mkv");
    super::mux_packets_to_file(&out, &pkts, meta.width, meta.height, meta.fps, VideoCodec::Hevc, crate::config::ContainerFormat::Mkv, false).expect("mkv");
    let frames = crate::player::count_frames_for_test(&out);
    let _ = std::fs::remove_dir_all(&dir);
    println!("{} of {} frames decoded", frames, pkts.len());
    assert!(frames + 3 >= pkts.len());
}

#[test]
fn bookmarks_follow_cuts() {
    // The file keeps 2 to 10 s and 14 to 20 s of the source.
    let marks = [1_000, 5_000, 12_000, 15_000, 29_000];
    assert_eq!(super::kept_bookmarks(&[(2.0, 10.0), (14.0, 20.0)], &marks), vec![3_000, 9_000]);
}

/// `secs` of 30 fps video with a keyframe every half second and tones in the
/// game (440 Hz) and microphone (1 kHz) tracks.
fn clip_packets(secs: i64, codec: VideoCodec) -> Vec<EncodedPacket> {
    let mut pkts = Vec::new();
    for i in 0..secs * 30 {
        let key = i % 15 == 0;
        let data = match (codec, key) {
            (VideoCodec::H264, true) => {
                vec![0, 0, 0, 1, 0x67, 0x42, 0, 0x1E, 0x9A, 0x74, 5, 1, 0, 0, 0, 1, 0x68, 0xCE, 0x3C, 0x80, 0, 0, 0, 1, 0x65, 0x88, i as u8 + 1]
            }
            (VideoCodec::H264, false) => vec![0, 0, 0, 1, 0x41, 0x9A, i as u8 + 1],
            (VideoCodec::Hevc, true) => {
                let mut d = vec![0, 0, 0, 1, 0x40, 1, 12, 1, 0, 0, 0, 1, 0x42, 1, 1, 1, 0x60];
                d.extend_from_slice(&[0x11; 14]);
                d.extend_from_slice(&[0, 0, 0, 1, 0x44, 1, 0xC1, 0x72, 0, 0, 0, 1, 0x26, 1, 0xAF, i as u8 + 1]);
                d
            }
            (VideoCodec::Hevc, false) => vec![0, 0, 0, 1, 2, 1, 0xD0, i as u8 + 1],
            // Temporal delimiter, sequence header on keyframes, frame.
            (VideoCodec::Av1, true) => vec![0x12, 0, 0x0A, 6, 0, 0, 0, 0x42, 0xA7, 0xBF, 0x32, 2, 0x10, i as u8],
            (VideoCodec::Av1, false) => vec![0x12, 0, 0x32, 2, 0x30, i as u8],
        };
        let pts = i * 10_000_000 / 30;
        pkts.push(EncodedPacket { track: PacketTrack::Video, pts_100ns: pts, dts_100ns: pts, duration_100ns: 333_333, is_idr_keyframe: key, data: data.into() });
    }
    for (track, hz) in [(PacketTrack::GameAudio, 440.0_f32), (PacketTrack::MicAudio, 1000.0)] {
        for i in 0..secs * 100 {
            let mut pcm = Vec::with_capacity(1920);
            for n in 0..480 {
                let t = (i * 480 + n) as f32 / 48_000.0;
                let s = ((t * hz * std::f32::consts::TAU).sin() * 9_000.0) as i16;
                pcm.extend_from_slice(&s.to_le_bytes());
                pcm.extend_from_slice(&s.to_le_bytes());
            }
            pkts.push(EncodedPacket { track, pts_100ns: i * 100_000, dts_100ns: i * 100_000, duration_100ns: 100_000, is_idr_keyframe: false, data: pcm.into() });
        }
    }
    pkts
}

/// Zero crossings per second say which tone a track holds.
fn pitch(pcm: &[u8]) -> f32 {
    let s: Vec<i16> = pcm.as_chunks::<4>().0.iter().map(|f| i16::from_le_bytes([f[0], f[1]])).collect();
    let mid = &s[s.len() / 4..s.len() * 3 / 4];
    let crossings = mid.windows(2).filter(|w| (w[0] < 0) != (w[1] < 0)).count();
    crossings as f32 / 2.0 / (mid.len() as f32 / 48_000.0)
}

/// GitHub issue #9: an MKV is cut like an MP4, into an MP4 with every track.
#[test]
fn mkv_clips_can_be_edited() {
    if !temp_has_room() {
        return;
    }
    use crate::config::ContainerFormat;
    use super::mp4_parse::read_movie;
    let dir = std::env::temp_dir().join(format!("rewarp_mkv_edit_{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    for codec in [VideoCodec::H264, VideoCodec::Hevc, VideoCodec::Av1] {
        let pkts = clip_packets(6, codec);
        let (mkv, mp4, cut) = (dir.join("a.mkv"), dir.join("a.mp4"), dir.join("cut.mp4"));
        for (path, container) in [(&mkv, ContainerFormat::Mkv), (&mp4, ContainerFormat::Mp4)] {
            let _ = std::fs::remove_file(path);
            super::mux_packets_to_file(path, &pkts, 640, 360, 30, codec, container, true).expect("mux");
        }
        let meta = probe_mp4_metadata(&mkv).expect("probe mkv");
        assert_eq!((meta.width, meta.height, meta.fps, meta.track_count), (640, 360, 30, 4));
        assert_eq!(meta.codec, codec.short_name());
        assert!((meta.duration_secs - 6.0).abs() < 0.05, "{}", meta.duration_secs);
        let names = super::probe_mp4_audio_track_names(&mkv);
        assert_eq!(names, super::probe_mp4_audio_track_names(&mp4));
        assert_eq!(names, ["Rewarp Mix", "Game Audio", "Microphone"]);

        // Both files hold the same frames at the same times, and the same header.
        let (a, b) = (read_movie(&mkv).unwrap().tracks, read_movie(&mp4).unwrap().tracks);
        assert_eq!(a[0].stsd_box, b[0].stsd_box);
        let (fa, fb) = (std::fs::read(&mkv).unwrap(), std::fs::read(&mp4).unwrap());
        assert_eq!(a[0].samples.len(), 180);
        for (x, y) in a[0].samples.iter().zip(&b[0].samples) {
            let bytes = |f: &[u8], s: &super::MuxedSample| f[s.offset as usize..][..s.size as usize].to_vec();
            assert_eq!(bytes(&fa, x), bytes(&fb, y));
            assert_eq!(x.is_sync, y.is_sync);
            assert!(x.duration_ticks.abs_diff(y.duration_ticks) <= 1);
        }

        let spec = super::ClipEditSpec { start_secs: 2.0, end_secs: 5.0, cut_ranges: &[(3.0, 4.0)], ..Default::default() };
        let (meta, kept) = super::edit_mp4_with_segments(&mkv, &cut, &spec).expect("edit mkv");
        assert!((meta.duration_secs - 2.0).abs() < 0.6, "{}", meta.duration_secs);
        assert_eq!(meta.track_count, 4);
        assert_eq!(super::probe_mp4_audio_track_names(&cut), names);
        assert_eq!(super::kept_bookmarks(&kept, &[2_500]), [500]);
        let sound = crate::player::decode_audio_tracks_for_export(&cut, 2.0);
        let labels: Vec<&str> = sound.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(labels, ["Game Audio", "Microphone"]);
        assert!((pitch(&sound[0].1) - 440.0).abs() < 25.0);
        assert!((pitch(&sound[1].1) - 1000.0).abs() < 50.0);
        assert!(super::edit_mp4_lossless(&mkv, &dir.join("b.mkv"), &spec).is_err());
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Muting one track of an MKV takes out that one, and leaves it out of the mix.
#[test]
fn muting_a_track_works_on_mkv() {
    if !temp_has_room() {
        return;
    }
    let dir = std::env::temp_dir().join(format!("rewarp_mkv_mute_{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let (mkv, out) = (dir.join("a.mkv"), dir.join("out.mp4"));
    super::mux_packets_to_file(&mkv, &clip_packets(3, VideoCodec::H264), 640, 360, 30, VideoCodec::H264, crate::config::ContainerFormat::Mkv, true).unwrap();
    let source = crate::player::decode_audio_tracks_for_export(&mkv, 3.0);
    let spec = super::ClipEditSpec { start_secs: 0.0, end_secs: 3.0, muted_audio_tracks: &[1], ..Default::default() };
    super::edit_mp4_lossless(&mkv, &out, &spec).expect("edit");
    let sound = crate::player::decode_audio_tracks_for_export(&out, 3.0);
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(source.iter().map(|(n, p)| (n.as_str(), (pitch(p) / 100.0).round() as i32)).collect::<Vec<_>>(), [("Game Audio", 4), ("Microphone", 10)]);
    assert_eq!(sound.len(), 1);
    assert!((pitch(&sound[0].1) - 440.0).abs() < 25.0, "{}", pitch(&sound[0].1));
}

/// MKVs from other programs: 1 ms times, block groups, laced sound, unknown
/// sizes, B-frames, and an end that was cut off.
#[test]
fn foreign_mkv_files_are_read() {
    use super::mp4_parse::read_movie;
    let el = |id: &[u8], body: &[u8]| {
        let mut v = id.to_vec();
        v.extend_from_slice(&(0x1000_0000_u32 | body.len() as u32).to_be_bytes());
        v.extend_from_slice(body);
        v
    };
    let video = [el(&[0xD7], &[1]), el(&[0x83], &[1]), el(&[0x86], b"V_MPEG4/ISO/AVC"), el(&[0x63, 0xA2], &[1, 0x64, 0, 40, 0xFF, 0xE0, 0]), el(&[0xE0], &[el(&[0xB0], &[2, 0x80]), el(&[0xBA], &[1, 0x68])].concat())].concat();
    let audio = [el(&[0xD7], &[2]), el(&[0x83], &[2]), el(&[0x86], b"A_AAC"), el(&[0x63, 0xA2], &[0x12, 0x10]), el(&[0x53, 0x6E], b"Desktop")].concat();
    let mut f = el(&[0x1A, 0x45, 0xDF, 0xA3], &[]);
    f.extend_from_slice(&[0x18, 0x53, 0x80, 0x67, 0x01, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF]);
    f.extend(el(&[0xEC], &[0; 30]));
    f.extend(el(&[0x16, 0x54, 0xAE, 0x6B], &[el(&[0xAE], &video), el(&[0xAE], &audio)].concat()));
    f.extend_from_slice(&[0x1F, 0x43, 0xB6, 0x75, 0x01, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF]);
    f.extend(el(&[0xE7], &[0x03, 0xE8])); // 1000 ms
    f.extend(el(&[0xA3], &[0x81, 0, 0, 0x80, 1, 1, 1]));
    // Decoded second, shown fourth; then two B-frames, the last in a group.
    f.extend(el(&[0xA3], &[0x81, 0, 100, 0, 2, 2]));
    f.extend(el(&[0xA3], &[0x81, 0, 33, 0, 3]));
    f.extend(el(&[0xA0], &[el(&[0xA1], &[0x81, 0, 67, 0, 4]), el(&[0xFB], &[0x80])].concat()));
    // Three AAC packets of 2, 3 and 1 bytes in one block (EBML lacing).
    f.extend(el(&[0xA3], &[0x82, 0, 0, 0x86, 2, 0x82, 0xC0, 7, 7, 8, 8, 8, 9]));
    f.extend_from_slice(&[0xA3, 0x90, 0x81, 0, 120]);
    let path = std::env::temp_dir().join(format!("rewarp_foreign_{}.mkv", std::process::id()));
    std::fs::write(&path, &f).unwrap();
    let tracks = read_movie(&path).map(|m| m.tracks);
    let frames = super::probe_mp4_frame_times(&path);
    let _ = std::fs::remove_file(&path);
    let tracks = tracks.unwrap();
    let v: Vec<_> = tracks[0].samples.iter().map(|s| (s.size, s.is_sync)).collect();
    assert_eq!(v, [(3, true), (2, false), (1, false), (1, false)]);
    assert_eq!(frames.iter().map(|t| (t * 1000.0).round() as i32).collect::<Vec<_>>(), [0, 33, 67, 100]);
    assert_eq!((tracks[0].width, tracks[0].height), (640, 360));
    let bytes: Vec<&[u8]> = tracks[1].samples.iter().map(|s| &f[s.offset as usize..][..s.size as usize]).collect();
    assert_eq!(bytes, [&[7_u8, 7][..], &[8, 8, 8], &[9]]);
    assert_eq!((tracks[1].timescale, tracks[1].handler_name.as_str()), (44_100, "Desktop"));
}
