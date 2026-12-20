//! Full-resolution screenshots.
//!
//! The preferred source is the frame the capture pipeline is already reading
//! (WGC or desktop duplication). The pipeline copies that texture into a CPU
//! staging texture and maps it on a later tick without waiting, so recording
//! never stalls on the readback. When no pipeline is running (or it never
//! delivers a frame), [`capture_gdi`] grabs the game window or the primary
//! desktop instead. PNG encoding and the disk write always run on a worker
//! thread, never on the capture thread.

use std::path::{Path, PathBuf};
use std::sync::mpsc;

use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::Graphics::Direct3D11::{
    ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D, D3D11_CPU_ACCESS_READ,
    D3D11_MAPPED_SUBRESOURCE, D3D11_MAP_FLAG_DO_NOT_WAIT, D3D11_MAP_READ, D3D11_TEXTURE2D_DESC,
    D3D11_USAGE_STAGING,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_B8G8R8A8_UNORM_SRGB, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::DXGI_ERROR_WAS_STILL_DRAWING;
use windows::Win32::Graphics::Gdi::{
    BitBlt, ClientToScreen, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject,
    GetDC, GetDIBits, ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, CAPTUREBLT,
    DIB_RGB_COLORS, SRCCOPY,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetClientRect, GetSystemMetrics, IsIconic, IsWindow, SM_CXSCREEN, SM_CYSCREEN,
};

/// A captured frame: tightly packed BGRA rows, top-down.
pub struct RawFrame {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

pub type FrameSender = mpsc::Sender<RawFrame>;

/// Ticks a readback may stay pending before it is abandoned (the worker then
/// falls back to GDI).
const MAX_PENDING_TICKS: u32 = 120;

/// An in-flight GPU -> CPU copy of one captured frame.
pub struct GpuReadback {
    staging: ID3D11Texture2D,
    width: u32,
    height: u32,
    tx: FrameSender,
    ticks: u32,
}

pub enum ReadbackPoll {
    Pending(GpuReadback),
    Done,
}

/// Copies `src` into a new staging texture. Returns `None` (and drops `tx`,
/// which tells the waiting worker to use its fallback) when the frame is not
/// 8-bit BGRA, e.g. an HDR float surface.
///
/// # Safety
/// `src` must belong to `device`, and `context` must be its immediate context.
pub unsafe fn begin_readback(
    device: &ID3D11Device,
    context: &ID3D11DeviceContext,
    src: &ID3D11Texture2D,
    tx: FrameSender,
) -> Option<GpuReadback> {
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    src.GetDesc(&mut desc);
    if desc.Format != DXGI_FORMAT_B8G8R8A8_UNORM && desc.Format != DXGI_FORMAT_B8G8R8A8_UNORM_SRGB {
        return None;
    }
    if desc.Width == 0 || desc.Height == 0 || desc.SampleDesc.Count != 1 {
        return None;
    }
    let staging_desc = D3D11_TEXTURE2D_DESC {
        Width: desc.Width,
        Height: desc.Height,
        MipLevels: 1,
        ArraySize: 1,
        Format: desc.Format,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_STAGING,
        BindFlags: 0,
        CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
        MiscFlags: 0,
    };
    let mut staging: Option<ID3D11Texture2D> = None;
    device
        .CreateTexture2D(&staging_desc, None, Some(&mut staging))
        .ok()?;
    let staging = staging?;
    if desc.MipLevels == 1 && desc.ArraySize == 1 {
        context.CopyResource(&staging, src);
    } else {
        context.CopySubresourceRegion(&staging, 0, 0, 0, 0, src, 0, None);
    }
    Some(GpuReadback {
        staging,
        width: desc.Width,
        height: desc.Height,
        tx,
        ticks: 0,
    })
}

impl GpuReadback {
    /// Tries to map the staging texture without blocking. On success the
    /// pixels go to the worker and the readback is finished.
    ///
    /// # Safety
    /// `context` must be the immediate context the copy was issued on.
    pub unsafe fn poll(mut self, context: &ID3D11DeviceContext) -> ReadbackPoll {
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        match context.Map(
            &self.staging,
            0,
            D3D11_MAP_READ,
            D3D11_MAP_FLAG_DO_NOT_WAIT.0 as u32,
            Some(&mut mapped),
        ) {
            Ok(()) => {}
            Err(e) if e.code() == DXGI_ERROR_WAS_STILL_DRAWING => {
                self.ticks += 1;
                if self.ticks >= MAX_PENDING_TICKS {
                    return ReadbackPoll::Done;
                }
                return ReadbackPoll::Pending(self);
            }
            Err(_) => return ReadbackPoll::Done,
        }
        let row_bytes = self.width as usize * 4;
        let pitch = mapped.RowPitch as usize;
        let mut bgra = Vec::with_capacity(row_bytes * self.height as usize);
        if !mapped.pData.is_null() && pitch >= row_bytes {
            let base = mapped.pData as *const u8;
            for y in 0..self.height as usize {
                let row = std::slice::from_raw_parts(base.add(y * pitch), row_bytes);
                bgra.extend_from_slice(row);
            }
        }
        context.Unmap(&self.staging, 0);
        if bgra.len() == row_bytes * self.height as usize {
            let _ = self.tx.send(RawFrame {
                width: self.width,
                height: self.height,
                bgra,
            });
        }
        ReadbackPoll::Done
    }
}

/// Grabs the client area of `hwnd` (when it is a live, visible window) or the
/// primary monitor with GDI.
pub fn capture_gdi(hwnd: Option<isize>) -> Result<RawFrame, String> {
    unsafe {
        let (x, y, w, h) = match hwnd.map(|h| HWND(h as *mut _)) {
            Some(win) if IsWindow(win).as_bool() && !IsIconic(win).as_bool() => {
                let mut rc = RECT::default();
                GetClientRect(win, &mut rc).map_err(|e| format!("GetClientRect: {e}"))?;
                let mut origin = POINT { x: 0, y: 0 };
                let _ = ClientToScreen(win, &mut origin);
                (origin.x, origin.y, rc.right - rc.left, rc.bottom - rc.top)
            }
            _ => (0, 0, GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)),
        };
        if w <= 0 || h <= 0 {
            return Err("Nothing to capture (zero-size area)".to_owned());
        }
        let screen = GetDC(HWND::default());
        if screen.is_invalid() {
            return Err("GetDC failed".to_owned());
        }
        let mem = CreateCompatibleDC(screen);
        let bmp = CreateCompatibleBitmap(screen, w, h);
        let old = SelectObject(mem, bmp);
        let blt = BitBlt(mem, 0, 0, w, h, screen, x, y, SRCCOPY | CAPTUREBLT);
        let mut info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bgra = vec![0_u8; w as usize * h as usize * 4];
        let lines = if blt.is_ok() {
            GetDIBits(
                mem,
                bmp,
                0,
                h as u32,
                Some(bgra.as_mut_ptr().cast()),
                &mut info,
                DIB_RGB_COLORS,
            )
        } else {
            0
        };
        SelectObject(mem, old);
        let _ = DeleteObject(bmp);
        let _ = DeleteDC(mem);
        ReleaseDC(HWND::default(), screen);
        if lines != h {
            return Err("Screen capture failed".to_owned());
        }
        Ok(RawFrame {
            width: w as u32,
            height: h as u32,
            bgra,
        })
    }
}

/// Swaps BGRA to RGBA and forces alpha opaque (GDI and some capture surfaces
/// leave it at zero, which would make the PNG transparent).
pub fn bgra_to_opaque_rgba(buf: &mut [u8]) {
    for px in buf.chunks_exact_mut(4) {
        px.swap(0, 2);
        px[3] = 255;
    }
}

/// `"<Game> <YYYY-MM-DD HH-MM-SS>.png"`, with the game name made file-safe.
pub fn screenshot_file_name(game: &str, t: LocalTime) -> String {
    let safe = crate::library::sanitize_filename(game);
    format!(
        "{safe} {:04}-{:02}-{:02} {:02}-{:02}-{:02}.png",
        t.year, t.month, t.day, t.hour, t.minute, t.second
    )
}

/// Picks a path in `dir` that does not exist yet, adding " (2)", " (3)", ...
/// when two screenshots land in the same second.
pub fn unique_screenshot_path(dir: &Path, file_name: &str) -> PathBuf {
    let first = dir.join(file_name);
    if !first.exists() {
        return first;
    }
    let stem = file_name.strip_suffix(".png").unwrap_or(file_name);
    for n in 2..1000 {
        let p = dir.join(format!("{stem} ({n}).png"));
        if !p.exists() {
            return p;
        }
    }
    first
}

/// Encodes `frame` as PNG at `path`, via a temporary file so a failed write
/// never leaves a truncated PNG behind.
pub fn save_png(path: &Path, mut frame: RawFrame) -> Result<(), String> {
    use image::codecs::png::{CompressionType, FilterType, PngEncoder};
    use image::ImageEncoder;

    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("create folder: {e}"))?;
    }
    bgra_to_opaque_rgba(&mut frame.bgra);
    let tmp = path.with_extension("png.tmp");
    let res = (|| {
        let file = std::fs::File::create(&tmp).map_err(|e| format!("create file: {e}"))?;
        let w = std::io::BufWriter::with_capacity(1 << 20, file);
        PngEncoder::new_with_quality(w, CompressionType::Fast, FilterType::Adaptive)
            .write_image(
                &frame.bgra,
                frame.width,
                frame.height,
                image::ExtendedColorType::Rgba8,
            )
            .map_err(|e| format!("encode png: {e}"))?;
        std::fs::rename(&tmp, path).map_err(|e| format!("rename png: {e}"))
    })();
    if res.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    res
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LocalTime {
    pub year: u16,
    pub month: u16,
    pub day: u16,
    pub hour: u16,
    pub minute: u16,
    pub second: u16,
}

pub fn local_time_now() -> LocalTime {
    #[repr(C)]
    #[derive(Default)]
    struct SystemTime {
        year: u16,
        month: u16,
        day_of_week: u16,
        day: u16,
        hour: u16,
        minute: u16,
        second: u16,
        milliseconds: u16,
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GetLocalTime(st: *mut SystemTime);
    }
    let mut st = SystemTime::default();
    unsafe { GetLocalTime(&mut st) };
    LocalTime {
        year: st.year,
        month: st.month,
        day: st.day,
        hour: st.hour,
        minute: st.minute,
        second: st.second,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_name_format() {
        let t = LocalTime {
            year: 2026,
            month: 3,
            day: 7,
            hour: 9,
            minute: 5,
            second: 2,
        };
        assert_eq!(
            screenshot_file_name("Elden Ring", t),
            "Elden Ring 2026-03-07 09-05-02.png"
        );
        assert_eq!(
            screenshot_file_name("A:B/C", t),
            "A_B_C 2026-03-07 09-05-02.png"
        );
    }

    #[test]
    fn bgra_swaps_and_sets_alpha() {
        let mut px = vec![1, 2, 3, 0, 10, 20, 30, 40];
        bgra_to_opaque_rgba(&mut px);
        assert_eq!(px, vec![3, 2, 1, 255, 30, 20, 10, 255]);
    }

    #[test]
    fn unique_path_adds_suffix() {
        let dir = std::env::temp_dir().join(format!("rewind_ss_test_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let name = "Game 2026-01-01 00-00-00.png";
        assert_eq!(unique_screenshot_path(&dir, name), dir.join(name));
        std::fs::write(dir.join(name), b"x").unwrap();
        assert_eq!(
            unique_screenshot_path(&dir, name),
            dir.join("Game 2026-01-01 00-00-00 (2).png")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_png_round_trip() {
        let dir = std::env::temp_dir().join(format!("rewind_ss_png_{}", std::process::id()));
        let path = dir.join("shot.png");
        let frame = RawFrame {
            width: 2,
            height: 1,
            bgra: vec![255, 0, 0, 0, 0, 0, 255, 0],
        };
        save_png(&path, frame).unwrap();
        let img = image::open(&path).unwrap().to_rgba8();
        assert_eq!(img.get_pixel(0, 0).0, [0, 0, 255, 255]);
        assert_eq!(img.get_pixel(1, 0).0, [255, 0, 0, 255]);
        assert!(!dir.join("shot.png.tmp").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
