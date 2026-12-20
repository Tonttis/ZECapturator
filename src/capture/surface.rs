//! Desktop duplication, and the GPU step that scales the picture and turns it
//! into the encoder's colour format.

use super::*;

/// How many pictures of this size the encoder gets to work with.
pub(super) fn nv12_pool_size_for(w: u32, h: u32) -> usize {
    const BUDGET: u64 = 96 * 1024 * 1024;
    let picture = u64::from(w.max(1)) * u64::from(h.max(1)) * 3 / 2;
    (BUDGET / picture.max(1)).clamp(6, 12) as usize
}

/// The output of the main graphics card that shows this screen, or its first.
unsafe fn output_for(device: &ID3D11Device, monitor: Option<HMONITOR>) -> windows::core::Result<IDXGIOutput> {
    let card = device.cast::<IDXGIDevice>()?.GetAdapter()?;
    for i in 0.. {
        let output = card.EnumOutputs(i)?;
        let desc = output.GetDesc()?;
        if monitor.is_none_or(|m| m == desc.Monitor) {
            return Ok(output);
        }
    }
    Err(windows::Win32::Foundation::E_FAIL.into())
}

pub(super) unsafe fn detect_output_hdr(device: &ID3D11Device, monitor: Option<HMONITOR>) -> bool {
    let colours = output_for(device, monitor).and_then(|o| o.cast::<IDXGIOutput6>()?.GetDesc1());
    colours.is_ok_and(|d| {
        [DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020, DXGI_COLOR_SPACE_RGB_FULL_G10_NONE_P709].contains(&d.ColorSpace)
    })
}

/// Desktop duplication of a screen. An error when it is on another graphics
/// card: better another way to capture it than the wrong screen.
pub(super) unsafe fn duplicate_monitor(
    device: &ID3D11Device,
    monitor: Option<HMONITOR>,
    hdr: bool,
) -> windows::core::Result<IDXGIOutputDuplication> {
    let output = output_for(device, monitor)?;
    // Windows hands out HDR pictures only when asked for them.
    let formats = [DXGI_FORMAT_R16G16B16A16_FLOAT, DXGI_FORMAT_B8G8R8A8_UNORM];
    let hdr_able = if hdr { output.cast::<IDXGIOutput5>().ok() } else { None };
    match hdr_able.and_then(|o| o.DuplicateOutput1(device, 0, &formats).ok()) {
        Some(copy) => Ok(copy),
        None => output.cast::<IDXGIOutput1>()?.DuplicateOutput(device),
    }
}

/// Scales pictures and turns them into the encoder's colour format, all on the
/// graphics card. Draws into a pool of pictures the encoder reads from.
pub(super) struct Scaler {
    device: ID3D11VideoDevice,
    context: ID3D11VideoContext,
    kind: ID3D11VideoProcessorEnumerator,
    processor: ID3D11VideoProcessor,
    pub(super) pool: Vec<(ID3D11Texture2D, ID3D11VideoProcessorOutputView)>,
}

/// What the scaler makes of what.
#[derive(Clone, Copy)]
pub(super) struct Scaling {
    pub(super) from: (u32, u32),
    pub(super) to: (u32, u32),
    pub(super) fps: u32,
    pub(super) nv12: bool,
    pub(super) full_range: bool,
}

impl Scaler {
    pub(super) unsafe fn new(
        device: &ID3D11Device,
        context: &ID3D11DeviceContext,
        scaling: Scaling,
    ) -> windows::core::Result<Self> {
        let (vdev, vctx) = (device.cast()?, context.cast()?);
        create_scaler(device, vdev, vctx, scaling)
    }

    /// Draws `src` into a picture of the pool.
    pub(super) unsafe fn draw(&self, src: &ID3D11Texture2D, index: usize) -> windows::core::Result<ID3D11Texture2D> {
        let desc = D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC {
            FourCC: 0,
            ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D,
            Anonymous: D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC_0 {
                Texture2D: D3D11_TEX2D_VPIV { MipSlice: 0, ArraySlice: 0 },
            },
        };
        let mut view = None;
        self.device.CreateVideoProcessorInputView(src, &self.kind, &desc, Some(&mut view))?;
        let mut stream = D3D11_VIDEO_PROCESSOR_STREAM {
            Enable: true.into(),
            pInputSurface: ManuallyDrop::new(view),
            ..Default::default()
        };
        let (tex, target) = &self.pool[index];
        let res = self.context.VideoProcessorBlt(&self.processor, target, 0, std::slice::from_ref(&stream));
        ManuallyDrop::drop(&mut stream.pInputSurface);
        res.map(|()| tex.clone())
    }
}

/// Width and height of a picture, and its format.
pub(super) fn desc_of(tex: &ID3D11Texture2D) -> D3D11_TEXTURE2D_DESC {
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    // SAFETY: only fills in `desc`.
    unsafe { tex.GetDesc(&mut desc) };
    desc
}

unsafe fn create_scaler(
    device: &ID3D11Device,
    vdev: ID3D11VideoDevice,
    vctx: ID3D11VideoContext,
    scaling: Scaling,
) -> windows::core::Result<Scaler> {
    let Scaling { from, to, fps, nv12, full_range } = scaling;
    // A window with an odd size only loses its last row or column.
    let seen = if (from.0 & !1, from.1 & !1) == to { to } else { from };
    let rate = DXGI_RATIONAL { Numerator: fps, Denominator: 1 };
    let kind = vdev.CreateVideoProcessorEnumerator(&D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
        InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
        InputFrameRate: rate,
        InputWidth: from.0,
        InputHeight: from.1,
        OutputFrameRate: rate,
        OutputWidth: to.0,
        OutputHeight: to.1,
        Usage: if seen == to { D3D11_VIDEO_USAGE_OPTIMAL_SPEED } else { D3D11_VIDEO_USAGE_OPTIMAL_QUALITY },
    })?;
    let processor = vdev.CreateVideoProcessor(&kind, 0)?;

    let whole = |(w, h): (u32, u32)| RECT { left: 0, top: 0, right: w as i32, bottom: h as i32 };
    vctx.VideoProcessorSetStreamSourceRect(&processor, 0, true, Some(&whole(seen)));
    vctx.VideoProcessorSetStreamDestRect(&processor, 0, true, Some(&whole(to)));
    vctx.VideoProcessorSetOutputTargetRect(&processor, true, Some(&whole(to)));
    // Bit 0: for processing, not for showing. Bit 2: BT.709. Bits 4 and 5:
    // 1 = TV range, 2 = full.
    let colours = |range: u32| D3D11_VIDEO_PROCESSOR_COLOR_SPACE { _bitfield: 1 | 1 << 2 | range << 4 };
    vctx.VideoProcessorSetStreamColorSpace(&processor, 0, &colours(2));
    vctx.VideoProcessorSetOutputColorSpace(&processor, &colours(if full_range { 2 } else { 1 }));
    // None of the driver's "improvements".
    vctx.VideoProcessorSetStreamAutoProcessingMode(&processor, 0, false);
    for filter in [
        D3D11_VIDEO_PROCESSOR_FILTER_NOISE_REDUCTION,
        D3D11_VIDEO_PROCESSOR_FILTER_EDGE_ENHANCEMENT,
        D3D11_VIDEO_PROCESSOR_FILTER_ANAMORPHIC_SCALING,
    ] {
        vctx.VideoProcessorSetStreamFilter(&processor, 0, filter, false, 0);
    }

    let picture = D3D11_TEXTURE2D_DESC {
        Width: to.0,
        Height: to.1,
        MipLevels: 1,
        ArraySize: 1,
        Format: if nv12 { DXGI_FORMAT_NV12 } else { DXGI_FORMAT_B8G8R8A8_UNORM },
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
        ..Default::default()
    };
    let target = D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
        ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D,
        Anonymous: D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC_0 { Texture2D: D3D11_TEX2D_VPOV { MipSlice: 0 } },
    };
    let failed = windows::Win32::Foundation::E_FAIL;
    let pool = (0..nv12_pool_size_for(to.0, to.1))
        .map(|_| {
            let (mut texture, mut view) = (None, None);
            device.CreateTexture2D(&picture, None, Some(&mut texture))?;
            let texture: ID3D11Texture2D = texture.ok_or(failed)?;
            vdev.CreateVideoProcessorOutputView(&texture, &kind, &target, Some(&mut view))?;
            Ok((texture, view.ok_or(failed)?))
        })
        .collect::<windows::core::Result<Vec<_>>>()?;
    Ok(Scaler { device: vdev, context: vctx, kind, processor, pool })
}
