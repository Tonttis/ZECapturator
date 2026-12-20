//! Takes finished packets out of the encoder.

use super::*;

/// The encoder brings its own output buffers (MFT_OUTPUT_STREAM_PROVIDES_SAMPLES).
const BRINGS_BUFFERS: u32 = 0x100;
const MAX_BUFFER: u32 = 32 * 1024 * 1024;

/// Everything the encoder has finished. `times` are those of the pictures put
/// in; `ready` counts down what an asynchronous encoder has announced.
pub(super) unsafe fn drain_encoder(
    encoder: &mut HardwareEncoder,
    start_qpc: i64,
    duration: i64,
    times: &mut VecDeque<i64>,
    mut ready: Option<&mut usize>,
) -> Vec<EncodedPacket> {
    let mut out = Vec::new();
    let mft = encoder.mft.clone();
    let Ok(info) = mft.GetOutputStreamInfo(0) else { return out };
    let mut buffer_size = info.cbSize.max(512 * 1024);
    let mut format_changes = 0;
    while ready.as_ref().is_none_or(|n| **n > 0) {
        let sample = if info.dwFlags & BRINGS_BUFFERS != 0 {
            None
        } else {
            let (Ok(s), Ok(b)) = (MFCreateSample(), MFCreateMemoryBuffer(buffer_size)) else { break };
            let _ = s.AddBuffer(&b);
            Some(s)
        };
        let mut buf = MFT_OUTPUT_DATA_BUFFER {
            dwStreamID: 0,
            pSample: ManuallyDrop::new(sample),
            dwStatus: 0,
            pEvents: ManuallyDrop::new(None),
        };
        let res = mft.ProcessOutput(0, std::slice::from_mut(&mut buf), &mut 0);
        let sample = ManuallyDrop::into_inner(buf.pSample);
        drop(ManuallyDrop::into_inner(buf.pEvents));

        match res.map_err(|e| e.code()) {
            Ok(()) => {
                let time = times.pop_front().unwrap_or_else(qpc_now_100ns);
                out.extend(sample.and_then(|s| packet_of(&s, encoder, start_qpc, time, duration)));
                if let Some(n) = ready.as_deref_mut() {
                    *n -= 1;
                }
            }
            Err(MF_E_TRANSFORM_STREAM_CHANGE) if format_changes < 4 => {
                format_changes += 1;
                if let Ok(format) = mft.GetOutputAvailableType(0, 0) {
                    let _ = mft.SetOutputType(0, &format, 0);
                }
                let header = mft.GetOutputCurrentType(0).ok().and_then(|f| crate::mf::sequence_header(&f));
                if let Some(h) = header {
                    encoder.header = h;
                }
            }
            Err(MF_E_BUFFERTOOSMALL) if buffer_size < MAX_BUFFER => {
                buffer_size = (buffer_size * 2).min(MAX_BUFFER);
            }
            Err(MF_E_TRANSFORM_NEED_MORE_INPUT) => {
                if let Some(n) = ready.as_deref_mut() {
                    *n -= 1;
                }
                break;
            }
            Err(_) => break,
        }
    }
    out
}

unsafe fn packet_of(
    sample: &IMFSample,
    encoder: &mut HardwareEncoder,
    start_qpc: i64,
    time: i64,
    duration: i64,
) -> Option<EncodedPacket> {
    let buf = sample.ConvertToContiguousBuffer().ok()?;
    let (mut ptr, mut len) = (std::ptr::null_mut(), 0);
    buf.Lock(&mut ptr, None, Some(&mut len)).ok()?;
    let bytes = if ptr.is_null() { &[][..] } else { std::slice::from_raw_parts(ptr, len as usize) };
    let units = look_into(bytes, encoder.codec);
    if encoder.header.is_empty() {
        encoder.header.extend_from_slice(&units.setup);
    }
    let key = units.key || sample.GetUINT32(&MFSampleExtension_CleanPoint).unwrap_or(0) != 0;
    // Every key frame carries the decoder setup, so a clip can start at any.
    let header = if key && units.setup.is_empty() { &encoder.header[..] } else { &[] };
    let data = [header, bytes].concat();
    let empty = bytes.is_empty();
    let _ = buf.Unlock();
    if empty {
        return None;
    }

    let pts = match sample.GetSampleTime() {
        Ok(rel) if rel >= 0 => start_qpc + rel,
        _ => time,
    };
    Some(EncodedPacket {
        track: PacketTrack::Video,
        pts_100ns: pts,
        dts_100ns: pts,
        duration_100ns: sample.GetSampleDuration().unwrap_or(duration).max(10_000),
        is_idr_keyframe: key,
        data: data.into(),
    })
}

#[derive(Default)]
struct Units {
    /// The decoder setup (SPS, PPS, VPS), with start codes.
    setup: Vec<u8>,
    key: bool,
}

/// Goes through an H.264 or HEVC packet up to the picture itself, which comes
/// last and is by far the largest part.
fn look_into(data: &[u8], codec: VideoCodec) -> Units {
    let mut units = Units::default();
    if codec == VideoCodec::Av1 {
        return units;
    }
    // Where the unit that is being read begins, if it is part of the setup.
    let mut setup_from: Option<usize> = None;
    let mut i = 0;
    while i + 3 < data.len() {
        if data[i..i + 3] != [0, 0, 1] {
            i += 1;
            continue;
        }
        let start = if i > 0 && data[i - 1] == 0 { i - 1 } else { i };
        if let Some(from) = setup_from.take() {
            units.setup.extend_from_slice(&data[from..start]);
        }
        let first = data[i + 3];
        let (setup, key, picture) = match codec {
            VideoCodec::H264 => (matches!(first & 0x1F, 7 | 8), first & 0x1F == 5, matches!(first & 0x1F, 1..=5)),
            _ => {
                let kind = (first >> 1) & 0x3F;
                (matches!(kind, 32..=34), matches!(kind, 19..=21), kind < 32)
            }
        };
        if picture {
            units.key = key;
            return units;
        }
        if setup {
            setup_from = Some(start);
        }
        i += 3;
    }
    if let Some(from) = setup_from {
        units.setup.extend_from_slice(&data[from..]);
    }
    units
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn setup_and_key_frames_are_found() {
        let sps = [0, 0, 0, 1, 0x67, 1, 2];
        let pps = [0, 0, 1, 0x68, 3];
        let key = [0, 0, 0, 1, 0x65, 9, 9, 0, 0, 1, 0x67, 7];
        let u = look_into(&[&sps[..], &pps, &key].concat(), VideoCodec::H264);
        assert!(u.key);
        assert_eq!(u.setup, [&sps[..], &pps].concat());

        let u = look_into(&[0, 0, 0, 1, 0x41, 5, 5], VideoCodec::H264);
        assert!(!u.key && u.setup.is_empty());

        // HEVC: VPS (32), then a key picture (19).
        let u = look_into(&[0, 0, 0, 1, 0x40, 1, 7, 0, 0, 1, 0x26, 1, 8], VideoCodec::Hevc);
        assert!(u.key);
        assert_eq!(u.setup, [0, 0, 0, 1, 0x40, 1, 7]);
        // Setup alone, up to the end.
        assert_eq!(look_into(&sps, VideoCodec::H264).setup, sps);
        assert!(!look_into(&key, VideoCodec::Av1).key);
    }
}
