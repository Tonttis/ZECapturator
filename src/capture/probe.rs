//! Measures once how many pixels per second the encoder can take.

use std::time::{Duration, Instant};

use super::*;
use crate::pace::Pacer;

/// What the encoder managed in pixels per second, and whether it can do
/// 120 fps in H.264.
pub fn probe_encode_budget(hw: &HardwareInfo) -> (u64, bool) {
    let _timer = crate::win_ffi::TimerPeriodGuard::acquire_1ms();
    let codec = if hw.supports_hevc { VideoCodec::Hevc } else { VideoCodec::H264 };
    let mut best = 0;
    for res in [Resolution::K4, Resolution::P1440, Resolution::P1080, Resolution::P720] {
        let Some(fps) = frames_per_sec(hw, codec, res, Duration::from_millis(1200)) else {
            continue;
        };
        let (w, h) = res.dimensions().unwrap_or((1920, 1080));
        best = best.max((fps * w as f64 * h as f64).round() as u64);
        if fps >= 100.0 {
            break;
        }
    }
    if !hw.supports_h264 || best < 1080 * 720 * 110 {
        return (best, false);
    }
    let res = if best >= 1920 * 1080 * 114 { Resolution::P1080 } else { Resolution::P720 };
    let h264 = frames_per_sec(hw, VideoCodec::H264, res, Duration::from_millis(600));
    (best, h264.is_some_and(|fps| fps >= 110.0))
}

pub(super) fn probe_config(hw: &HardwareInfo, codec: VideoCodec, resolution: Resolution) -> AppConfig {
    AppConfig {
        codec,
        encoder_preference: hw.native_encoder(),
        rate_control: RateControl::Cqp,
        cqp_qp: 22,
        resolution,
        fps: FrameRate::Fps120,
        capture_sharpen: crate::config::SharpenLevel::Off,
        ..AppConfig::default()
    }
}

/// Encodes at 120 fps for a while and counts what comes out.
fn frames_per_sec(hw: &HardwareInfo, codec: VideoCodec, res: Resolution, time: Duration) -> Option<f64> {
    let source = Source { upscale: true, ..Source::default() };
    let mut pipe = GpuCapturePipeline::open(&probe_config(hw, codec, res), hw, source)?;
    let _ = pipe.capture_and_encode_frame();
    let mut pace = Pacer::new(120);
    let start = Instant::now();
    let mut frames = 0;
    while start.elapsed() < time {
        frames += pipe.capture_and_encode_frame().len();
        pace.wait();
    }
    (frames > 0).then(|| frames as f64 / start.elapsed().as_secs_f64())
}
