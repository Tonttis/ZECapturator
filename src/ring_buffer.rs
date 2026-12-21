//! The replay buffer: the last seconds of encoded video and captured sound,
//! in memory. It survives format changes (window switch, resize, new
//! settings); `footage` hands out what can be saved. Must not touch files.

use std::collections::VecDeque;

mod data;
mod parts;
#[cfg(test)]
mod tests;

pub use data::PacketData;
pub use parts::{build_parts, useful_parts, FootagePart, Gaps, StreamFormat, MAX_HELD_GAP_100NS, MIN_PART_SECS};

use crate::config::VideoCodec;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PacketTrack {
    Video,
    GameAudio,
    VoiceAudio,
    MusicAudio,
    MicAudio,
}

#[derive(Debug, Clone)]
pub struct EncodedPacket {
    pub track: PacketTrack,
    pub pts_100ns: i64,
    pub dts_100ns: i64,
    pub duration_100ns: i64,
    pub is_idr_keyframe: bool,
    pub data: PacketData,
}

pub struct CompressedRingBuffer {
    packets: VecDeque<EncodedPacket>,
    /// Number of the front packet; every packet ever pushed counts one.
    front_seq: u64,
    /// Number and time of each keyframe in the buffer.
    keys: VecDeque<(u64, i64)>,
    /// Formats and the number of the first packet they apply to.
    formats: VecDeque<(u64, StreamFormat)>,
    gaps: Gaps,
    max_duration_100ns: i64,
    max_bytes_cap: usize,
    /// A lower cap that applies once the footage fits it: a switch to a
    /// lighter format must not throw away what is already there.
    next_cap: Option<usize>,
    used_bytes: usize,
    video_end_100ns: Option<i64>,
    latest_pts_100ns: i64,
}

impl CompressedRingBuffer {
    pub fn new(max_duration_secs: u32, max_bytes_cap: usize) -> Self {
        Self {
            packets: VecDeque::new(),
            front_seq: 0,
            keys: VecDeque::new(),
            formats: VecDeque::new(),
            gaps: Gaps::default(),
            max_duration_100ns: (max_duration_secs.max(1) as i64) * 10_000_000,
            max_bytes_cap,
            next_cap: None,
            used_bytes: 0,
            video_end_100ns: None,
            latest_pts_100ns: i64::MIN,
        }
    }

    /// The game sound packets after `pts_100ns`, oldest first; the bytes are
    /// shared, so this is cheap to call often.
    pub fn game_audio_since(&self, pts_100ns: i64) -> Vec<(i64, PacketData)> {
        self.packets
            .iter()
            .filter(|p| p.track == PacketTrack::GameAudio && p.pts_100ns > pts_100ns)
            .map(|p| (p.pts_100ns, p.data.clone()))
            .collect()
    }

    pub fn set_budget(&mut self, max_duration_secs: u32, max_bytes_cap: usize) {
        self.max_duration_100ns = (max_duration_secs.max(1) as i64) * 10_000_000;
        if max_bytes_cap == 0 {
            self.max_bytes_cap = 0;
            self.next_cap = None;
            self.clear();
            return;
        }
        if max_bytes_cap < self.used_bytes {
            self.next_cap = Some(max_bytes_cap);
        } else {
            self.max_bytes_cap = max_bytes_cap;
            self.next_cap = None;
        }
        self.evict_by_time();
    }

    /// The video that follows was encoded as `format`. What is already in the
    /// buffer stays.
    pub fn begin_stream(&mut self, format: StreamFormat) {
        self.formats.push_back((self.front_seq + self.packets.len() as u64, format));
        self.drop_old_formats();
    }

    pub fn preallocate(&mut self) {
        if self.max_bytes_cap == 0 {
            self.clear();
            return;
        }
        let secs = (self.max_duration_100ns / 10_000_000).max(1) as usize;
        let want = secs.saturating_mul(320).clamp(1_024, 98_304);
        if self.packets.capacity() < want {
            self.packets.reserve(want.saturating_sub(self.packets.len()));
        }
    }

    fn evict_front(&mut self) {
        if let Some(removed) = self.packets.pop_front() {
            self.used_bytes = self.used_bytes.saturating_sub(removed.data.len());
            self.front_seq += 1;
            while self.keys.front().is_some_and(|&(seq, _)| seq < self.front_seq) {
                self.keys.pop_front();
            }
        }
    }

    fn drop_old_formats(&mut self) {
        while self.formats.get(1).is_some_and(|&(seq, _)| seq <= self.front_seq) {
            self.formats.pop_front();
        }
    }

    /// Drops what is older than the window, but keeps the keyframe the window
    /// needs to start: the buffer always holds at least the whole window.
    fn evict_by_time(&mut self) {
        if self.packets.is_empty() {
            return;
        }
        if let Some(end) = self.video_end_100ns {
            let cutoff = self.gaps.squeeze(end) - self.max_duration_100ns;
            let mut keep = None;
            for &(_, pts) in &self.keys {
                if self.gaps.squeeze(pts) > cutoff {
                    break;
                }
                keep = Some(pts);
            }
            let Some(keep) = keep else { return };
            while let Some(front) = self.packets.front() {
                let over = match front.track {
                    PacketTrack::Video => front.pts_100ns < keep,
                    _ => front.pts_100ns + front.duration_100ns <= keep,
                };
                if !over {
                    break;
                }
                self.evict_front();
            }
            if self.keys.front().is_some_and(|&(_, pts)| pts == keep) {
                self.gaps.forget_before(keep);
            }
        } else {
            let cutoff = self.latest_pts_100ns.saturating_sub(self.max_duration_100ns);
            while self.packets.front().is_some_and(|p| p.pts_100ns < cutoff) {
                self.evict_front();
            }
        }
        self.drop_old_formats();
        if let Some(cap) = self.next_cap.filter(|&cap| self.used_bytes <= cap) {
            self.max_bytes_cap = cap;
            self.next_cap = None;
        }
    }

    pub fn push(&mut self, packet: EncodedPacket) {
        let pkt_len = packet.data.len();
        if self.max_bytes_cap == 0 || pkt_len > self.max_bytes_cap {
            return;
        }
        let is_video = packet.track == PacketTrack::Video;
        if let Some(end) = self.video_end_100ns {
            let gap = packet.pts_100ns - end;
            if gap > MAX_HELD_GAP_100NS {
                if !is_video {
                    // Sound without a picture must not push the video out.
                    return;
                }
                self.gaps.add(packet.pts_100ns, gap);
            }
        }
        while self.used_bytes.saturating_add(pkt_len) > self.max_bytes_cap && !self.packets.is_empty() {
            self.evict_front();
        }
        self.latest_pts_100ns = self.latest_pts_100ns.max(packet.pts_100ns);
        if is_video {
            let end = packet.pts_100ns + packet.duration_100ns;
            self.video_end_100ns = Some(self.video_end_100ns.map_or(end, |e| e.max(end)));
            if packet.is_idr_keyframe {
                self.keys.push_back((self.front_seq + self.packets.len() as u64, packet.pts_100ns));
            }
        }
        self.used_bytes += pkt_len;
        self.packets.push_back(packet);
        self.evict_by_time();
    }

    /// Empties the buffer. The current format stays known.
    pub fn clear(&mut self) {
        self.front_seq += self.packets.len() as u64;
        self.packets.clear();
        self.keys.clear();
        self.gaps = Gaps::default();
        self.used_bytes = 0;
        self.video_end_100ns = None;
        self.latest_pts_100ns = i64::MIN;
        self.drop_old_formats();
    }

    pub fn len(&self) -> usize {
        self.packets.len()
    }

    pub fn is_empty(&self) -> bool {
        self.packets.is_empty()
    }

    pub fn total_bytes(&self) -> usize {
        self.used_bytes
    }

    pub fn has_keyframe(&self) -> bool {
        !self.keys.is_empty()
    }

    /// Capture time at which the newest video ends.
    pub fn video_end_100ns(&self) -> Option<i64> {
        self.video_end_100ns
    }

    /// A copy of everything in the buffer (the bytes are shared). Quick, so it
    /// can be taken under the lock; sorting it out is up to `Footage`.
    pub fn footage(&self) -> Footage {
        Footage {
            packets: self.packets.iter().cloned().collect(),
            front_seq: self.front_seq,
            formats: self.formats.iter().copied().collect(),
        }
    }
}

/// A copy of the buffer, see [`CompressedRingBuffer::footage`].
pub struct Footage {
    packets: Vec<EncodedPacket>,
    front_seq: u64,
    formats: Vec<(u64, StreamFormat)>,
}

impl Footage {
    /// The last `window_secs` of recorded time, oldest part first. Each part
    /// starts on a keyframe, so the first is a little longer than asked for.
    pub fn parts(self, window_secs: u32) -> Vec<FootagePart> {
        let window = i64::from(window_secs.max(1)) * 10_000_000;
        let unknown = StreamFormat { width: 0, height: 0, fps: 0, codec: VideoCodec::H264 };
        let mut runs: Vec<(StreamFormat, Vec<EncodedPacket>)> = Vec::new();
        let mut audio = Vec::new();
        let mut formats = self.formats.into_iter().peekable();
        let mut current = unknown;
        let mut fresh = true;
        for (seq, p) in (self.front_seq..).zip(self.packets) {
            while let Some((_, f)) = formats.next_if(|&(from, _)| from <= seq) {
                current = f;
                fresh = true;
            }
            if p.track != PacketTrack::Video {
                audio.push(p);
                continue;
            }
            if fresh {
                runs.push((current, Vec::new()));
                fresh = false;
            }
            if let Some(run) = runs.last_mut() {
                run.1.push(p);
            }
        }
        build_parts(runs, audio, |newest| newest - window)
    }
}
