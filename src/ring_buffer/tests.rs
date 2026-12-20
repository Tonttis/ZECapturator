use super::*;

const SEC: i64 = 10_000_000;
const HD: StreamFormat = StreamFormat { width: 1920, height: 1080, fps: 30, codec: VideoCodec::H264 };
const WIDE: StreamFormat = StreamFormat { width: 2560, height: 1440, fps: 30, codec: VideoCodec::H264 };

/// 30 fps video with a keyframe every two seconds and 10 ms sound packets.
/// `level` ends up in the parameter sets.
fn record(ring: &mut CompressedRingBuffer, from: i64, secs: i64, level: u8) {
    for i in 0..secs * 30 {
        let key = i % 60 == 0;
        let mut data = vec![0, 0, 0, 1, 0x67, 0x64, 0, level, 0, 0, 0, 1, 0x68, 1, 2];
        data.extend_from_slice(&[0, 0, 0, 1, 0x65, 9, 9]);
        let pts = from + i * SEC / 30;
        for k in 0..3 {
            let a = pts + k * SEC / 100;
            ring.push(EncodedPacket {
                track: PacketTrack::GameAudio,
                pts_100ns: a,
                dts_100ns: a,
                duration_100ns: SEC / 100,
                is_idr_keyframe: false,
                data: vec![0_u8; 1920].into(),
            });
        }
        ring.push(EncodedPacket {
            track: PacketTrack::Video,
            pts_100ns: pts,
            dts_100ns: pts,
            duration_100ns: SEC / 30,
            is_idr_keyframe: key,
            data: if key { data.into() } else { vec![0, 0, 0, 1, 0x41, 7].into() },
        });
    }
}

fn saved(ring: &CompressedRingBuffer, secs: u32) -> Vec<FootagePart> {
    useful_parts(ring.footage().parts(secs))
}

#[test]
fn a_full_buffer_gives_at_least_the_chosen_length() {
    let mut ring = CompressedRingBuffer::new(60, 1 << 30);
    ring.begin_stream(HD);
    // Every phase of the keyframe interval, where 59 of 60 s used to come out.
    for secs in 61..=64 {
        ring.clear();
        record(&mut ring, 5 * SEC, secs, 40);
        let parts = saved(&ring, 60);
        assert_eq!(parts.len(), 1);
        assert!((60.0..62.1).contains(&parts[0].secs()), "{} s after {secs} s", parts[0].secs());
        assert!(parts[0].packets[0].is_idr_keyframe);
    }
}

#[test]
fn switching_the_window_keeps_one_full_clip() {
    let mut ring = CompressedRingBuffer::new(60, 1 << 30);
    ring.begin_stream(HD);
    record(&mut ring, 0, 80, 40);
    // Desktop to game: the encoder restarts with the same settings.
    ring.begin_stream(HD);
    record(&mut ring, 80 * SEC + SEC / 2, 2, 40);
    let parts = saved(&ring, 60);
    assert_eq!(parts.len(), 1, "same format: one file");
    assert!(parts[0].secs() >= 60.0, "{}", parts[0].secs());
    let mut last = i64::MIN;
    for p in parts[0].packets.iter().filter(|p| p.track == PacketTrack::Video) {
        assert!(p.pts_100ns > last);
        last = p.pts_100ns;
    }
}

#[test]
fn a_new_size_never_costs_the_older_footage() {
    let mut ring = CompressedRingBuffer::new(60, 1 << 30);
    ring.begin_stream(HD);
    record(&mut ring, 0, 80, 40);
    ring.begin_stream(WIDE);
    record(&mut ring, 80 * SEC, 1, 50);
    // Right after the switch: the long part, not a clip of one second.
    let parts = saved(&ring, 60);
    assert_eq!(parts.len(), 1);
    assert_eq!(parts[0].format, HD);
    assert!(parts[0].secs() >= 59.0, "{}", parts[0].secs());
    // Later: both, each in its own format, and together the whole window.
    ring.begin_stream(WIDE);
    record(&mut ring, 81 * SEC, 19, 50);
    let parts = saved(&ring, 60);
    assert_eq!(parts.iter().map(|p| p.format).collect::<Vec<_>>(), [HD, WIDE]);
    assert!(parts.iter().map(FootagePart::secs).sum::<f64>() >= 60.0);
    for p in &parts {
        assert!(p.packets.iter().any(|x| x.track == PacketTrack::GameAudio));
    }
}

#[test]
fn same_size_but_other_parameter_sets_are_not_joined() {
    let mut ring = CompressedRingBuffer::new(60, 1 << 30);
    ring.begin_stream(HD);
    record(&mut ring, 0, 10, 40);
    ring.begin_stream(HD);
    record(&mut ring, 10 * SEC, 10, 41);
    assert_eq!(saved(&ring, 60).len(), 2);
}

#[test]
fn sleep_and_idle_time_are_cut_out() {
    let mut ring = CompressedRingBuffer::new(60, 1 << 30);
    ring.begin_stream(HD);
    record(&mut ring, 0, 70, 40);
    // The PC slept for an hour.
    let woke = 3_670 * SEC;
    ring.begin_stream(HD);
    record(&mut ring, woke, 5, 40);
    let parts = saved(&ring, 60);
    assert_eq!(parts.len(), 1);
    assert!((60.0..62.1).contains(&parts[0].secs()), "{}", parts[0].secs());
    // A bookmark set after waking is found near the end.
    let at = parts[0].offset_of(woke + 3 * SEC).expect("in the clip");
    assert!((at - (parts[0].end_100ns - parts[0].start_100ns - 2 * SEC)).abs() < 100);
    // Sound stays in step with the picture.
    let newest_audio = parts[0].packets.iter().filter(|p| p.track == PacketTrack::GameAudio).map(|p| p.pts_100ns + p.duration_100ns).max();
    assert!((newest_audio.unwrap() - parts[0].end_100ns).abs() < SEC / 10);
}

#[test]
fn sound_alone_does_not_push_the_video_out() {
    let mut ring = CompressedRingBuffer::new(30, 1 << 30);
    ring.begin_stream(HD);
    record(&mut ring, 0, 30, 40);
    // The picture is gone for two minutes while sound goes on.
    for i in 0..12_000_i64 {
        let pts = 30 * SEC + i * SEC / 100;
        ring.push(EncodedPacket {
            track: PacketTrack::MicAudio,
            pts_100ns: pts,
            dts_100ns: pts,
            duration_100ns: SEC / 100,
            is_idr_keyframe: false,
            data: vec![0_u8; 1920].into(),
        });
    }
    assert!(saved(&ring, 30)[0].secs() >= 29.9);
}

#[test]
fn a_smaller_budget_waits_until_the_footage_fits() {
    let mut ring = CompressedRingBuffer::new(20, 1 << 30);
    ring.begin_stream(HD);
    record(&mut ring, 0, 25, 40);
    let used = ring.total_bytes();
    ring.set_budget(20, used - 1000);
    assert_eq!(ring.total_bytes(), used);
    assert!(saved(&ring, 20)[0].secs() >= 20.0);
}
