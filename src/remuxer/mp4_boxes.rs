//! Builds MP4 boxes: the index (`moov`) with its tracks, the descriptions of
//! pictures and sound, and the head of a new file. Reads no files and does not
//! decide which tracks go in a clip.

use std::fs::File;
use std::io::{BufWriter, Seek, SeekFrom, Write};

use super::mp4_parse::{be_u32, iter_boxes};
use super::video_nals::ParamSets;
use super::MuxedSample;
use crate::config::VideoCodec;

/// 1.0 as MP4 writes it in most places.
const ONE: u32 = 0x0001_0000;

pub(super) fn write_box<W: Write>(w: &mut W, tag: [u8; 4], payload: &[u8]) -> std::io::Result<()> {
    w.write_all(&(8 + payload.len() as u32).to_be_bytes())?;
    w.write_all(&tag)?;
    w.write_all(payload)
}

pub(super) fn box_bytes(tag: [u8; 4], payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(8 + payload.len());
    // Writing to memory cannot fail.
    let _ = write_box(&mut out, tag, payload);
    out
}

/// A box around several parts.
fn join(tag: [u8; 4], parts: &[&[u8]]) -> Vec<u8> {
    box_bytes(tag, &parts.concat())
}

/// A box of fixed size that is zero but for a few numbers.
fn fields(tag: [u8; 4], size: usize, values: &[(usize, &[u8])]) -> Vec<u8> {
    let mut body = vec![0; size];
    for (at, value) in values {
        body[*at..at + value.len()].copy_from_slice(value);
    }
    box_bytes(tag, &body)
}

/// A box that is a list of entries, with their number in front.
fn table(tag: [u8; 4], version: u8, entries: impl ExactSizeIterator<Item = Vec<u8>>) -> Vec<u8> {
    let mut body = vec![version, 0, 0, 0];
    body.extend((entries.len() as u32).to_be_bytes());
    entries.for_each(|e| body.extend(e));
    box_bytes(tag, &body)
}

/// A track of a new file.
pub(super) struct Track<'a> {
    pub kind: Kind<'a>,
    pub timescale: u32,
    pub ticks: u64,
    pub stsd: &'a [u8],
    pub samples: &'a [MuxedSample],
}

#[derive(Clone, Copy)]
pub(super) enum Kind<'a> {
    Video { width: u32, height: u32 },
    /// Players play the one that is `on`, and let you choose among the others.
    Sound { name: &'a str, on: bool },
}

impl Track<'_> {
    /// Length in thousandths of a second.
    fn ms(&self) -> u32 {
        (self.ticks * 1000 / u64::from(self.timescale)).max(1) as u32
    }

    fn trak(&self, id: u32) -> Vec<u8> {
        let media_head = match self.kind {
            Kind::Video { .. } => box_bytes(*b"vmhd", &[0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0]),
            Kind::Sound { .. } => box_bytes(*b"smhd", &[0; 8]),
        };
        // The data is in this very file.
        let here = join(*b"dref", &[&[0, 0, 0, 0, 0, 0, 0, 1], &box_bytes(*b"url ", &[0, 0, 0, 1])]);
        let samples = sample_tables(self.stsd, self.samples, matches!(self.kind, Kind::Video { .. }));
        let media = join(*b"minf", &[&media_head, &box_bytes(*b"dinf", &here), &samples]);

        let (handler, name) = match self.kind {
            Kind::Video { .. } => (b"vide", "Rewind Video"),
            Kind::Sound { name, .. } => (b"soun", name),
        };
        let handler = join(*b"hdlr", &[&[0; 8], handler, &[0; 12], name.as_bytes(), &[0]]);
        // 0x55C4: the language is not known.
        let (timescale, ticks) = (self.timescale.to_be_bytes(), (self.ticks as u32).to_be_bytes());
        let head = fields(*b"mdhd", 24, &[(12, &timescale), (16, &ticks), (20, &[0x55, 0xC4])]);
        join(*b"trak", &[&self.tkhd(id), &join(*b"mdia", &[&head, &handler, &media])])
    }

    fn tkhd(&self, id: u32) -> Vec<u8> {
        let (width, height, on, group, volume) = match self.kind {
            Kind::Video { width, height } => (width, height, true, 0, 0),
            Kind::Sound { on, .. } => (0, 0, on, u16::from(!on), 0x0100_u16),
        };
        fields(
            *b"tkhd",
            84,
            &[
                (3, &[if on { 3 } else { 2 }]),
                (12, &id.to_be_bytes()),
                (20, &self.ms().to_be_bytes()),
                (34, &group.to_be_bytes()),
                (36, &volume.to_be_bytes()),
                // Not turned or scaled.
                (40, &ONE.to_be_bytes()),
                (56, &ONE.to_be_bytes()),
                (72, &0x4000_0000_u32.to_be_bytes()),
                (76, &(width << 16).to_be_bytes()),
                (80, &(height << 16).to_be_bytes()),
            ],
        )
    }
}

/// What goes into the `moov` box of a file with these tracks. It is as long as
/// the first one, or as the longest if `longest`.
pub(super) fn build_moov(tracks: &[Track<'_>], longest: bool) -> Vec<u8> {
    let compared = if longest { tracks.len() } else { 1 };
    let ms = tracks.iter().take(compared).map(Track::ms).max().unwrap_or(1);
    let next_id = tracks.len() as u32 + 1;
    let mut moov = fields(
        *b"mvhd",
        100,
        &[
            (12, &1000_u32.to_be_bytes()),
            (16, &ms.to_be_bytes()),
            (20, &ONE.to_be_bytes()),
            (24, &0x0100_u16.to_be_bytes()),
            (36, &ONE.to_be_bytes()),
            (52, &ONE.to_be_bytes()),
            (68, &0x4000_0000_u32.to_be_bytes()),
            (96, &next_id.to_be_bytes()),
        ],
    );
    for (id, track) in (1..).zip(tracks) {
        moov.extend(track.trak(id));
    }
    moov
}

/// How often each value comes in a row.
fn runs<T: PartialEq>(values: impl Iterator<Item = T>) -> Vec<(u32, T)> {
    let mut out: Vec<(u32, T)> = Vec::new();
    for value in values {
        match out.last_mut() {
            Some((n, last)) if *last == value => *n += 1,
            _ => out.push((1, value)),
        }
    }
    out
}

/// `stbl`: how long each sample is, how big, and where.
fn sample_tables(stsd: &[u8], samples: &[MuxedSample], is_video: bool) -> Vec<u8> {
    let run = |(n, value): &(u32, [u8; 4])| [n.to_be_bytes(), *value].concat();
    let mut body = stsd.to_vec();
    let lengths = runs(samples.iter().map(|s| s.duration_ticks.to_be_bytes()));
    body.extend(table(*b"stts", 0, lengths.iter().map(run)));
    if samples.iter().any(|s| s.cts_offset != 0) {
        let offsets = runs(samples.iter().map(|s| s.cts_offset.to_be_bytes()));
        // Version 1 allows negative ones.
        let version = u8::from(samples.iter().any(|s| s.cts_offset < 0));
        body.extend(table(*b"ctts", version, offsets.iter().map(run)));
    }
    let keys: Vec<u32> = (1..).zip(samples).filter(|(_, s)| s.is_sync).map(|(n, _)| n).collect();
    if is_video && !keys.is_empty() {
        body.extend(table(*b"stss", 0, keys.iter().map(|n| n.to_be_bytes().to_vec())));
    }
    // Every sample is a chunk of its own.
    body.extend(table(*b"stsc", 0, [[1_u32; 3].map(u32::to_be_bytes).concat()].into_iter()));
    let sizes: Vec<u8> = samples.iter().flat_map(|s| s.size.to_be_bytes()).collect();
    body.extend(join(*b"stsz", &[&[0; 8], &(samples.len() as u32).to_be_bytes(), &sizes]));
    if samples.iter().any(|s| u32::try_from(s.offset).is_err()) {
        body.extend(table(*b"co64", 0, samples.iter().map(|s| s.offset.to_be_bytes().to_vec())));
    } else {
        body.extend(table(*b"stco", 0, samples.iter().map(|s| (s.offset as u32).to_be_bytes().to_vec())));
    }
    box_bytes(*b"stbl", &body)
}

/// `stsd` with one description.
fn one_description(tag: [u8; 4], entry: &[u8]) -> Vec<u8> {
    join(*b"stsd", &[&[0, 0, 0, 0, 0, 0, 0, 1], &box_bytes(tag, entry)])
}

/// The decoder setup box (avcC / hvcC / av1C). MKV stores its body, without
/// the 8-byte box header, as `CodecPrivate`.
pub(super) fn video_config_box(codec: VideoCodec, p: &ParamSets) -> Vec<u8> {
    match codec {
        VideoCodec::H264 => avcc(&p.sps, &p.pps),
        VideoCodec::Hevc => hvcc(&p.vps, &p.sps, &p.pps),
        VideoCodec::Av1 => box_bytes(*b"av1C", &av1_config(&p.av1_header)),
    }
}

pub(super) fn build_video_stsd(codec: VideoCodec, width: u32, height: u32, params: &ParamSets) -> Vec<u8> {
    video_stsd(codec, width, height, &video_config_box(codec, params))
}

/// `cfg_box` is the decoder setup box, see [`video_config_box`].
pub(super) fn video_stsd(codec: VideoCodec, width: u32, height: u32, cfg_box: &[u8]) -> Vec<u8> {
    let tag = match codec {
        VideoCodec::H264 => *b"avc1",
        VideoCodec::Hevc => *b"hvc1",
        VideoCodec::Av1 => *b"av01",
    };
    let mut entry = vec![0_u8; 78];
    entry[7] = 1;
    entry[24..26].copy_from_slice(&(width as u16).to_be_bytes());
    entry[26..28].copy_from_slice(&(height as u16).to_be_bytes());
    // 72 dpi both ways, one frame per sample, 24 bits, no colour table.
    entry[28..32].copy_from_slice(&0x0048_0000_u32.to_be_bytes());
    entry[32..36].copy_from_slice(&0x0048_0000_u32.to_be_bytes());
    entry[41] = 1;
    entry[75] = 24;
    entry[76..78].copy_from_slice(&[0xFF, 0xFF]);
    entry.extend_from_slice(cfg_box);
    entry.extend(square_pixels());
    one_description(tag, &entry)
}

fn square_pixels() -> Vec<u8> {
    box_bytes(*b"pasp", &[0, 0, 0, 1, 0, 0, 0, 1])
}

/// Says that pixels are square, if a description does not say anything.
pub(super) fn ensure_video_stsd_pasp(stsd_box: &[u8]) -> Vec<u8> {
    let mut out = stsd_box.to_vec();
    // Box head (8), number of descriptions (8), then the description: its
    // head (8), fixed fields (78), boxes.
    let size = be_u32(stsd_box, 16) as usize;
    let end = 16 + size;
    if stsd_box.get(4..8) != Some(b"stsd") || be_u32(stsd_box, 12) != 1 || size < 86 || end > stsd_box.len() {
        return out;
    }
    if iter_boxes(&stsd_box[102..end]).iter().any(|(tag, _)| tag == b"pasp") {
        return out;
    }
    let pasp = square_pixels();
    let grown = |at: usize| (be_u32(stsd_box, at) + pasp.len() as u32).to_be_bytes();
    out[0..4].copy_from_slice(&grown(0));
    out[16..20].copy_from_slice(&grown(16));
    out.splice(end..end, pasp);
    out
}

/// `av1C`: profile, level and tier from the sequence header, then the header
/// itself. Without one, a plain 8-bit main profile is assumed.
fn av1_config(header: &[u8]) -> Vec<u8> {
    // OBU type 1 with a one-byte size; then profile (3 bits), two flags that
    // are 0, no timing info, no display delay, one operating point (5 + 12
    // bits), level (5 bits) and, above level 7, the tier.
    let bits = |at: usize, n: usize| (at..at + n).fold(0_u8, |v, i| v << 1 | (header[2 + i / 8] >> (7 - i % 8) & 1));
    if header.len() < 6 || header[0] >> 3 & 15 != 1 || header[0] & 6 != 2 || bits(3, 4) != 0 {
        return vec![0x81, 0x04, 0x0C, 0x00];
    }
    let level = bits(24, 5);
    let tier = if level > 7 { bits(29, 1) } else { 0 };
    let mut b = vec![0x81, bits(0, 3) << 5 | level, tier << 7 | 0x0C, 0];
    b.extend_from_slice(header);
    b
}

/// H.264. Without its headers, those of a 1080p60 clip are assumed.
fn avcc(sps: &[Vec<u8>], pps: &[Vec<u8>]) -> Vec<u8> {
    const SPS: [u8; 27] = [
        0x67, 0x64, 0x00, 0x2A, 0xAC, 0xD9, 0x40, 0x78, 0x02, 0x27, 0xE5, 0xC0, 0x44, 0x00, 0x00, 0x03, 0x00, 0x04, 0x00,
        0x00, 0x03, 0x00, 0xF0, 0x3C, 0x60, 0xC6, 0x58,
    ];
    const PPS: [u8; 6] = [0x68, 0xEB, 0xE3, 0xCB, 0x22, 0xC0];
    let sps = sps.first().map_or(&SPS[..], |s| s);
    let pps = pps.first().map_or(&PPS[..], |p| p);
    let profile = |i: usize| sps.get(i).copied().unwrap_or(SPS[i]);
    let head = [1, profile(1), profile(2), profile(3), 0xFF, 0xE1];
    let len = |nal: &[u8]| (nal.len() as u16).to_be_bytes();
    join(*b"avcC", &[&head, &len(sps), sps, &[1], &len(pps), pps])
}

/// The first bytes of a NAL without its "emulation prevention" bytes.
fn unescape(nal: &[u8], want: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(want);
    let mut zeros = 0;
    for &b in nal {
        if out.len() == want {
            break;
        }
        if zeros >= 2 && b == 3 {
            zeros = 0;
            continue;
        }
        zeros = if b == 0 { zeros + 1 } else { 0 };
        out.push(b);
    }
    out
}

fn hvcc(vps: &[Vec<u8>], sps: &[Vec<u8>], pps: &[Vec<u8>]) -> Vec<u8> {
    let mut b = vec![1, 0x01, 0x60, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x99];
    // Profile, tier, constraints and level as the encoder wrote them.
    if let Some(s) = sps.first().map(|s| unescape(s, 16)).filter(|s| s.len() >= 15) {
        b[1..13].copy_from_slice(&s[3..15]);
    }
    // Nothing special, 4:2:0, 8 bits; one temporal layer, 4-byte lengths.
    b.extend([0xF0, 0x00, 0xFC, 0xFD, 0xF8, 0xF8, 0, 0, 0x0F]);
    let headers = [(32_u8, vps), (33, sps), (34, pps)];
    let headers: Vec<(u8, &Vec<u8>)> = headers.into_iter().filter_map(|(kind, nals)| Some((kind, nals.first()?))).collect();
    b.push(headers.len() as u8);
    for (kind, nal) in headers {
        b.extend([0x80 | kind, 0, 1]);
        b.extend((nal.len() as u16).to_be_bytes());
        b.extend(nal);
    }
    box_bytes(*b"hvcC", &b)
}

/// Description of 48 kHz stereo sound, 16 bit.
fn sound_entry(more: &[u8]) -> Vec<u8> {
    let mut entry = vec![0_u8; 28];
    entry[7] = 1;
    entry[17] = 2;
    entry[19] = 16;
    entry[24..26].copy_from_slice(&48_000_u16.to_be_bytes());
    entry.extend_from_slice(more);
    entry
}

pub(super) fn build_pcm_sowt_stsd() -> Vec<u8> {
    one_description(*b"sowt", &sound_entry(&[]))
}

/// `asc` is what the encoder says about its sound.
pub(super) fn build_aac_stsd(asc: &[u8]) -> Vec<u8> {
    let asc = if asc.is_empty() { &[0x11, 0x90] } else { &asc[..asc.len().min(200)] };
    // Parts in parts, each with its kind and length.
    let part = |kind: u8, body: &[&[u8]]| {
        let body = body.concat();
        [&[kind, body.len() as u8], &body[..]].concat()
    };
    let rate = 192_000_u32.to_be_bytes();
    // 0x40: AAC; 0x15: sound.
    let decoder = part(4, &[&[0x40, 0x15, 0, 0, 0], &rate, &rate, &part(5, &[asc])]);
    let stream = part(3, &[&[0, 1, 0], &decoder, &part(6, &[&[2]])]);
    one_description(*b"mp4a", &sound_entry(&join(*b"esds", &[&[0; 4], &stream])))
}

/// Writes what comes before the data and says where that begins.
pub(super) fn begin_mp4(f: &mut BufWriter<File>) -> Result<u64, String> {
    let write = |f: &mut BufWriter<File>| -> std::io::Result<u64> {
        write_box(f, *b"ftyp", b"isom\0\0\x02\0isomiso2avc1mp41")?;
        let at = f.stream_position()?;
        begin_mdat(f)?;
        Ok(at)
    };
    write(f).map_err(|e| format!("write mp4: {e}"))
}

/// The 8 spare bytes become a 64-bit size if the data needs one.
pub(super) fn begin_mdat(f: &mut BufWriter<File>) -> std::io::Result<()> {
    f.write_all(b"\0\0\0\x08free\0\0\0\0mdat")
}

/// Fills in the size of the data begun at `mdat_pos`.
pub(super) fn finish_mdat(f: &mut BufWriter<File>, mdat_pos: u64) -> Result<(), String> {
    let write = |f: &mut BufWriter<File>| -> std::io::Result<()> {
        let end = f.stream_position()?;
        match u32::try_from(end - (mdat_pos + 8)) {
            Ok(size) => {
                f.seek(SeekFrom::Start(mdat_pos + 8))?;
                f.write_all(&size.to_be_bytes())?;
            }
            Err(_) => {
                f.seek(SeekFrom::Start(mdat_pos))?;
                f.write_all(b"\0\0\0\x01mdat")?;
                f.write_all(&(end - mdat_pos).to_be_bytes())?;
            }
        }
        f.seek(SeekFrom::Start(end)).map(|_| ())
    };
    write(f).map_err(|e| format!("write mp4: {e}"))
}
