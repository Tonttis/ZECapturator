//! Turns the encoder's video packets into what MP4 and MKV store: each NAL
//! with its length in front, and the parameter sets (VPS/SPS/PPS) collected
//! for the file header. AV1 packets are already in the stored form.

use crate::config::VideoCodec;

#[derive(Default)]
pub(super) struct ParamSets {
    pub vps: Vec<Vec<u8>>,
    pub sps: Vec<Vec<u8>>,
    pub pps: Vec<Vec<u8>>,
    /// AV1's sequence header, stored in the file header.
    pub av1_header: Vec<u8>,
    /// Leave out later copies of sets that are already in the file header.
    pub drop_repeats: bool,
}

impl ParamSets {
    /// Converts one packet. Returns the stored bytes (empty when the packet
    /// held only parameter sets) and whether it contains a keyframe.
    pub(super) fn convert(&mut self, codec: VideoCodec, data: &[u8]) -> (Vec<u8>, bool) {
        if codec == VideoCodec::Av1 {
            return (data.to_vec(), false);
        }
        let mut out = Vec::with_capacity(data.len() + 16);
        let mut sync = false;
        let nals = annex_b_nals(data);
        if nals.is_empty() {
            out.extend_from_slice(&(data.len() as u32).to_be_bytes());
            out.extend_from_slice(data);
            return (out, false);
        }
        for nal in nals {
            let (list, key) = if codec == VideoCodec::H264 {
                let t = nal[0] & 0x1F;
                (match t { 7 => Some(&mut self.sps), 8 => Some(&mut self.pps), _ => None }, t == 5)
            } else {
                let t = (nal[0] >> 1) & 0x3F;
                (
                    match t { 32 => Some(&mut self.vps), 33 => Some(&mut self.sps), 34 => Some(&mut self.pps), _ => None },
                    (19..=21).contains(&t),
                )
            };
            // The first of each set goes to the header; later ones stay inline.
            if let Some(list) = list {
                if list.is_empty() {
                    list.push(nal.to_vec());
                    continue;
                }
                if self.drop_repeats && list.iter().any(|l| l == nal) {
                    continue;
                }
            }
            sync |= key;
            out.extend_from_slice(&(nal.len() as u32).to_be_bytes());
            out.extend_from_slice(nal);
        }
        (out, sync)
    }
}

pub(crate) fn annex_b_nals(data: &[u8]) -> Vec<&[u8]> {
    let mut starts = Vec::new();
    let mut i = 0;
    while i + 2 < data.len() {
        if i + 3 < data.len() && data[i] == 0 && data[i + 1] == 0 && data[i + 2] == 0 && data[i + 3] == 1 {
            starts.push((i, 4));
            i += 4;
        } else if data[i] == 0 && data[i + 1] == 0 && data[i + 2] == 1 {
            starts.push((i, 3));
            i += 3;
        } else {
            i += 1;
        }
    }
    if starts.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::with_capacity(starts.len());
    for idx in 0..starts.len() {
        let (pos, sc_len) = starts[idx];
        let payload_start = pos + sc_len;
        let payload_end = if idx + 1 < starts.len() {
            starts[idx + 1].0
        } else {
            data.len()
        };
        if payload_start < payload_end {
            out.push(&data[payload_start..payload_end]);
        }
    }
    out
}

/// An AV1 packet without its temporal delimiters, which MP4 leaves out.
pub(super) fn strip_av1_delimiters(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len());
    let mut at = 0;
    while at < data.len() {
        let head = data[at];
        let mut p = at + 1 + usize::from(head & 4 != 0);
        let mut size = 0_usize;
        if head & 2 != 0 {
            for shift in 0..8 {
                let Some(&b) = data.get(p) else { break };
                p += 1;
                size |= usize::from(b & 0x7F) << (shift * 7);
                if b & 0x80 == 0 {
                    break;
                }
            }
        } else {
            size = data.len().saturating_sub(p);
        }
        let end = p.saturating_add(size).min(data.len());
        if (head >> 3) & 15 != 2 {
            out.extend_from_slice(&data[at..end]);
        }
        at = end.max(at + 1);
    }
    out
}

/// The sequence header of an AV1 packet, with a size field as files need it.
pub(crate) fn av1_sequence_header(data: &[u8]) -> Option<Vec<u8>> {
    let mut at = 0;
    while at < data.len() {
        let head = data[at];
        let mut p = at + 1 + usize::from(head & 4 != 0);
        let mut size = 0_usize;
        if head & 2 != 0 {
            for shift in 0..8 {
                let b = *data.get(p)?;
                p += 1;
                size |= usize::from(b & 0x7F) << (shift * 7);
                if b & 0x80 == 0 {
                    break;
                }
            }
        } else {
            size = data.len().saturating_sub(p);
        }
        let end = p.checked_add(size).filter(|&e| e <= data.len())?;
        if (head >> 3) & 15 == 1 && size < 128 {
            let mut out = vec![0x0A, size as u8];
            out.extend_from_slice(&data[p..end]);
            return Some(out);
        }
        at = end.max(at + 1);
    }
    None
}

/// One packet as a file stores it, and whether it holds a keyframe. Collects
/// what the file header needs in `params`.
pub(super) fn stored_sample(params: &mut ParamSets, codec: VideoCodec, data: &[u8]) -> (Vec<u8>, bool) {
    if codec != VideoCodec::Av1 {
        return params.convert(codec, data);
    }
    if params.av1_header.is_empty() {
        params.av1_header = av1_sequence_header(data).unwrap_or_default();
    }
    (strip_av1_delimiters(data), false)
}
