//! How large clips get, and what the graphics card can keep up with.

use super::*;

impl AppConfig {
    pub fn estimated_clip_mb(&self) -> u32 {
        self.estimated_clip_mb_for((1920, 1080))
    }

    /// The expected video bitrate in Mbps for what is really captured.
    pub fn estimated_mbps_for(&self, source: (u32, u32)) -> f32 {
        match self.rate_control {
            RateControl::Cqp => {
                let res_scale = match self.resolution {
                    Resolution::K4 => 2.8,
                    Resolution::P1440 => 1.6,
                    Resolution::P1080 => 1.0,
                    Resolution::P720 => 0.55,
                    Resolution::Native => {
                        let px = self.resolution.resolved_pixel_count(source) as f32;
                        (px / (1920.0 * 1080.0)).clamp(0.45, 3.0)
                    }
                };
                let fps_scale = match self.fps {
                    FrameRate::Fps30 => 0.65,
                    FrameRate::Fps60 => 1.0,
                    FrameRate::Fps120 => 1.55,
                };
                let codec_scale = match self.codec {
                    VideoCodec::Hevc => 1.0,
                    VideoCodec::Av1 => 0.80,
                    VideoCodec::H264 => 1.35,
                };
                let qp = self.cqp_qp.clamp(14, 28) as f32;
                let qp_scale = 2.0_f32.powf((20.0 - qp) / 6.0);
                (24.0 * res_scale * fps_scale * codec_scale * qp_scale).clamp(4.0, 120.0)
            }
            RateControl::Cbr => self.bitrate_mbps as f32,
        }
    }

    pub fn estimated_clip_mb_for(&self, source: (u32, u32)) -> u32 {
        let total_secs = self.total_replay_window_secs() as f32;
        ((self.estimated_mbps_for(source) * total_secs) / 8.0).round() as u32
    }

    pub fn total_replay_window_secs(&self) -> u32 {
        let post = match self.clip_post_buffer_secs {
            5 | 10 | 15 => self.clip_post_buffer_secs,
            _ => 0,
        };
        self.clip_length.seconds().saturating_add(post)
    }

    pub fn ring_buffer_budget_bytes(&self) -> usize {
        self.ring_buffer_budget_bytes_for((1920, 1080))
    }

    pub fn ring_buffer_budget_bytes_for(&self, source: (u32, u32)) -> usize {
        self.ring_buffer_budget_bytes_for_window(source, self.total_replay_window_secs())
    }

    /// The memory the replay buffer may take for `window_secs` of footage. The
    /// window the buffer is asked to keep decides the budget, so a long window
    /// (a whole CS2 round) is never cut short by a budget sized for a short clip.
    pub fn ring_buffer_budget_bytes_for_window(&self, source: (u32, u32), window_secs: u32) -> usize {
        let clip_mb = ((self.estimated_mbps_for(source) * window_secs as f32) / 8.0).round() as u64;
        let audio_mb = (window_secs as u64 * 384) / 1024;
        let headroom_pct = match self.rate_control {
            RateControl::Cqp => 300,
            RateControl::Cbr => 125,
        };
        let with_headroom = (clip_mb.saturating_mul(headroom_pct) / 100) + audio_mb + 16;
        // The cap is only a ceiling (memory follows the real bitrate). It must
        // never cut a long replay short, so it may grow past 4 GB, but stays
        // under half of this PC's RAM and never below what the clip needs.
        let need = clip_mb + audio_mb + 16;
        let ram_mb = crate::win_ffi::physical_memory_bytes() / (1024 * 1024);
        let ceiling = if ram_mb > 0 { (ram_mb / 2).max(4096) } else { 4096 };
        with_headroom.min(ceiling).max(need).max(48) as usize * 1024 * 1024
    }

    /// About how much RAM the replay buffer really uses when full, in MB
    /// (the expected bitrate times the window, plus audio). Shown in Settings.
    pub fn replay_ram_estimate_mb(&self) -> u64 {
        let clip_mb = self.estimated_clip_mb() as u64;
        let audio_mb = (self.total_replay_window_secs() as u64 * 384) / 1024;
        clip_mb + audio_mb + 16
    }

    pub fn fits_encode_budget(&self, budget_pixels_per_sec: u64) -> bool {
        self.fits_encode_budget_for((1920, 1080), budget_pixels_per_sec)
    }

    pub fn fits_encode_budget_for(&self, source: (u32, u32), budget_pixels_per_sec: u64) -> bool {
        crate::config::fits_encode_budget(
            self.fps.pixel_rate_for(self.resolution, source),
            budget_pixels_per_sec,
        )
    }

    pub fn downgrade_to_encode_budget(&mut self, budget_pixels_per_sec: u64) -> bool {
        let h264_120_ok = self.h264_120fps_ok || budget_pixels_per_sec == 0;
        self.downgrade_to_encode_budget_for((1920, 1080), budget_pixels_per_sec, h264_120_ok)
    }

    pub fn downgrade_to_encode_budget_for(
        &mut self,
        source: (u32, u32),
        budget_pixels_per_sec: u64,
        h264_120_ok: bool,
    ) -> bool {
        let mut changed = false;
        if self.codec == VideoCodec::H264 && self.fps == FrameRate::Fps120 && !h264_120_ok {
            self.fps = FrameRate::Fps60;
            changed = true;
        }
        if budget_pixels_per_sec > 0 && !self.fits_encode_budget_for(source, budget_pixels_per_sec) {
            let max_px = self.resolution.resolved_pixel_count(source);
            let candidates: &[(Resolution, FrameRate)] = if self.fps == FrameRate::Fps120 {
                &[
                    (Resolution::P1080, FrameRate::Fps120),
                    (Resolution::P720, FrameRate::Fps120),
                    (Resolution::P1440, FrameRate::Fps60),
                    (Resolution::P1080, FrameRate::Fps60),
                    (Resolution::P720, FrameRate::Fps60),
                    (Resolution::P1080, FrameRate::Fps30),
                    (Resolution::P720, FrameRate::Fps30),
                ]
            } else {
                &[
                    (Resolution::P1440, FrameRate::Fps60),
                    (Resolution::P1080, FrameRate::Fps60),
                    (Resolution::P720, FrameRate::Fps60),
                    (Resolution::P1080, FrameRate::Fps30),
                    (Resolution::P720, FrameRate::Fps30),
                ]
            };
            let picked = candidates
                .iter()
                .copied()
                .find(|&(res, fps)| {
                    res.pixel_count() <= max_px
                        && !(self.codec == VideoCodec::H264 && fps == FrameRate::Fps120 && !h264_120_ok)
                        && crate::config::fits_encode_budget(
                            fps.pixel_rate(res),
                            budget_pixels_per_sec,
                        )
                })
                .unwrap_or((Resolution::P720, FrameRate::Fps30));
            if picked != (self.resolution, self.fps) {
                self.resolution = picked.0;
                self.fps = picked.1;
                changed = true;
            }
        }
        changed
    }
}
