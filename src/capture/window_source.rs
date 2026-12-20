//! Windows Graphics Capture: the picture of one window, or of a screen with the
//! mouse pointer in it.

use super::*;

const POOL_SIZE: i32 = 2;
const FORMAT: DirectXPixelFormat = DirectXPixelFormat::B8G8R8A8UIntNormalized;

pub(super) struct WgcCapture {
    _item: GraphicsCaptureItem,
    frame_pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    device: IDirect3DDevice,
    size: SizeInt32,
}

impl WgcCapture {
    /// `None` for the main screen.
    pub(super) fn of_monitor(device: &ID3D11Device, monitor: Option<HMONITOR>, cursor: bool) -> Option<Self> {
        // SAFETY: plain Windows calls, here and below.
        unsafe {
            let monitor =
                monitor.unwrap_or_else(|| MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY));
            if monitor.is_invalid() {
                return None;
            }
            Self::start(device, |interop| interop.CreateForMonitor(monitor), cursor)
        }
    }

    pub(super) fn of_window(device: &ID3D11Device, hwnd: isize, cursor: bool) -> Option<Self> {
        unsafe {
            let window = HWND(hwnd as *mut _);
            if !IsWindow(window).as_bool() {
                return None;
            }
            Self::start(device, |interop| interop.CreateForWindow(window), cursor)
        }
    }

    unsafe fn start(
        device: &ID3D11Device,
        item: impl FnOnce(&IGraphicsCaptureItemInterop) -> windows::core::Result<GraphicsCaptureItem>,
        cursor: bool,
    ) -> Option<Self> {
        if !GraphicsCaptureSession::IsSupported().unwrap_or(false) {
            return None;
        }
        let dxgi: IDXGIDevice = device.cast().ok()?;
        let device: IDirect3DDevice = CreateDirect3D11DeviceFromDXGIDevice(&dxgi).ok()?.cast().ok()?;
        let interop: IGraphicsCaptureItemInterop =
            windows::core::factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>().ok()?;
        let item = item(&interop).ok()?;
        let size = item.Size().ok()?;
        if size.Width <= 0 || size.Height <= 0 {
            return None;
        }
        let frame_pool =
            Direct3D11CaptureFramePool::CreateFreeThreaded(&device, FORMAT, POOL_SIZE, size).ok()?;
        let session = frame_pool.CreateCaptureSession(&item).ok()?;
        let _ = session.SetIsBorderRequired(false);
        let _ = session.SetIsCursorCaptureEnabled(cursor);
        let _ = session.SetMinUpdateInterval(windows::Foundation::TimeSpan { Duration: 0 });
        session.StartCapture().ok()?;
        Some(Self { _item: item, frame_pool, session, device, size })
    }

    pub(super) fn size(&self) -> (u32, u32) {
        (self.size.Width as u32, self.size.Height as u32)
    }

    /// Hands the newest picture to `use_it`, if there is one since last time.
    pub(super) fn latest<T>(&mut self, use_it: impl FnOnce(&ID3D11Texture2D) -> T) -> Option<T> {
        let mut latest = None;
        while let Ok(f) = self.frame_pool.TryGetNextFrame() {
            if let Some(older) = latest.replace(f) {
                let _ = older.Close();
            }
        }
        let frame = latest?;
        let size = frame.ContentSize().ok();
        let tex = frame
            .Surface()
            .and_then(|s| s.cast::<IDirect3DDxgiInterfaceAccess>())
            .and_then(|a| unsafe { a.GetInterface::<ID3D11Texture2D>() });
        let result = tex.ok().map(|t| use_it(&t));
        let _ = frame.Close();
        if let Some(size) = size.filter(|s| *s != self.size && s.Width >= 320 && s.Height >= 240) {
            let _ = self.frame_pool.Recreate(&self.device, FORMAT, POOL_SIZE, size);
            self.size = size;
        }
        result
    }
}

impl Drop for WgcCapture {
    fn drop(&mut self) {
        let _ = self.session.Close();
        let _ = self.frame_pool.Close();
    }
}
