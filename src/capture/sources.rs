//! Where the pictures come from. A game is recorded through its window, which
//! leaves out everything in front of it. When a game has the screen to itself
//! (exclusive full screen) Windows gives only black pictures of the window, or
//! one and then no more; until that ends, the screen is copied instead.

use windows::Win32::UI::Shell::{SHQueryUserNotificationState, QUNS_RUNNING_D3D_FULL_SCREEN};
use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;

use super::*;

/// In 100 ns, like all times here.
const SECOND: i64 = 10_000_000;
/// This long without a picture, or with black ones only, is too long.
const SILENT: i64 = SECOND * 4 / 10;

/// Desktop duplication of a screen. Windows ends it whenever the screen changes
/// its mode, and many times a second under a game in exclusive full screen.
/// There the first picture after opening is the game's own surface, which
/// nobody else may read and which looks black; good ones follow some
/// milliseconds later.
struct ScreenCopy {
    device: ID3D11Device,
    monitor: Option<HMONITOR>,
    hdr: bool,
    open: Option<IDXGIOutputDuplication>,
    /// It has given a picture since it was opened.
    works: bool,
    retry_at: i64,
    failures: u32,
}

impl ScreenCopy {
    const QUICK_TRIES: u32 = 60;

    fn new(device: &ID3D11Device, monitor: Option<HMONITOR>, hdr: bool) -> Self {
        Self { device: device.clone(), monitor, hdr, open: None, works: false, retry_at: 0, failures: 0 }
    }

    unsafe fn open(&mut self) -> bool {
        if self.open.is_none() && qpc_now_100ns() >= self.retry_at {
            self.works = false;
            match duplicate_monitor(&self.device, self.monitor, self.hdr) {
                Ok(copy) => self.open = Some(copy),
                Err(e) => {
                    if self.failures == 0 {
                        crate::log::warn("capture", &format!("the screen cannot be copied now: {e}"));
                    }
                    self.retry_later();
                }
            }
        }
        self.open.is_some()
    }

    /// At once for a while, since under a full screen game the next try mostly
    /// works. Then after half a second, one, two and at most four.
    fn retry_later(&mut self) {
        self.failures = (self.failures + 1).min(Self::QUICK_TRIES + 4);
        if self.has_given_up() {
            self.retry_at = qpc_now_100ns() + (SECOND / 4 << (self.failures - Self::QUICK_TRIES));
        }
    }

    fn has_given_up(&self) -> bool {
        self.failures > Self::QUICK_TRIES
    }

    unsafe fn latest<T>(&mut self, wait_ms: u32, mut use_it: impl FnMut(&ID3D11Texture2D) -> Option<T>) -> Option<T> {
        // A copy that was just ended should not cost a picture, so there is
        // some time to open it again and wait for its first good one.
        let until = qpc_now_100ns() + SECOND * 12 / 1000;
        let left_ms = || ((until - qpc_now_100ns()) / 10_000).max(0) as u32;
        loop {
            if !self.open() {
                return None;
            }
            let copy = self.open.clone()?;
            let (mut info, mut resource) = (DXGI_OUTDUPL_FRAME_INFO::default(), None);
            let wait_ms = if self.works { wait_ms } else { wait_ms.max(left_ms()) };
            match copy.AcquireNextFrame(wait_ms, &mut info, &mut resource) {
                Ok(()) => {
                    // The first one counts even if Windows says nothing changed.
                    let changed = info.LastPresentTime != 0 || info.AccumulatedFrames > 0 || !self.works;
                    let tex = resource.filter(|_| changed).and_then(|r| r.cast::<ID3D11Texture2D>().ok());
                    // Without HDR Windows promises this format; another one is
                    // the game's own surface.
                    let good = |t: &ID3D11Texture2D| self.hdr || desc_of(t).Format == DXGI_FORMAT_B8G8R8A8_UNORM;
                    let is_foreign = tex.as_ref().is_some_and(|t| !good(t));
                    let used = tex.filter(|_| !is_foreign).and_then(|t| use_it(&t));
                    let _ = copy.ReleaseFrame();
                    if used.is_some() {
                        self.works = true;
                        self.failures = 0;
                    }
                    if !is_foreign || left_ms() == 0 {
                        return used;
                    }
                }
                Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT => return None,
                // Another mode, or an admin prompt is in front. The recording
                // shows the last picture until it is back.
                Err(_) => {
                    self.open = None;
                    if !self.works {
                        self.retry_later();
                    }
                    if left_ms() == 0 {
                        return None;
                    }
                }
            }
        }
    }
}

/// Looks at some points of a picture to see whether all of it is black. The
/// answer comes a little later, so that nothing waits for the graphics card.
struct BlackCheck {
    points: ID3D11Texture2D,
    context: ID3D11DeviceContext,
    asked: bool,
}

impl BlackCheck {
    /// Across and down, spread evenly.
    const GRID: u32 = 5;

    unsafe fn new(device: &ID3D11Device) -> Option<Self> {
        let desc = D3D11_TEXTURE2D_DESC {
            Width: Self::GRID * Self::GRID,
            Height: 1,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_STAGING,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            ..Default::default()
        };
        let mut points = None;
        device.CreateTexture2D(&desc, None, Some(&mut points)).ok()?;
        Some(Self { points: points?, context: device.GetImmediateContext().ok()?, asked: false })
    }

    unsafe fn ask(&mut self, picture: &ID3D11Texture2D) {
        let desc = desc_of(picture);
        if self.asked || desc.Format != DXGI_FORMAT_B8G8R8A8_UNORM {
            return;
        }
        for i in 0..Self::GRID * Self::GRID {
            let at = |n: u32, size: u32| size * (2 * n + 1) / (2 * Self::GRID);
            let (x, y) = (at(i % Self::GRID, desc.Width), at(i / Self::GRID, desc.Height));
            let point = D3D11_BOX { left: x, top: y, front: 0, right: x + 1, bottom: y + 1, back: 1 };
            self.context.CopySubresourceRegion(&self.points, 0, i, 0, 0, picture, 0, Some(&point));
        }
        self.asked = true;
    }

    unsafe fn is_black(&mut self) -> Option<bool> {
        if !self.asked {
            return None;
        }
        let mut map = D3D11_MAPPED_SUBRESOURCE::default();
        self.context.Map(&self.points, 0, D3D11_MAP_READ, D3D11_MAP_FLAG_DO_NOT_WAIT.0 as u32, Some(&mut map)).ok()?;
        self.asked = false;
        let points = std::slice::from_raw_parts(map.pData.cast::<[u8; 4]>(), (Self::GRID * Self::GRID) as usize);
        let lit = points.iter().filter(|p| p[..3].iter().any(|c| *c > 2)).count();
        self.context.Unmap(&self.points, 0);
        // The mouse pointer is there even when the game is not.
        Some(lit <= 1)
    }
}

pub(super) struct Sources {
    device: ID3D11Device,
    /// The game's window; `None` for a screen.
    window: Option<isize>,
    monitor: Option<HMONITOR>,
    cursor: bool,
    hdr: bool,
    wgc: Option<WgcCapture>,
    /// When `wgc` gave its last picture, and the last that was not black. The
    /// second is only kept up to date while a game is in full screen.
    heard_at: i64,
    lit_at: i64,
    black: Option<BlackCheck>,
    copy: Option<ScreenCopy>,
    /// `copy` is there because of a game in full screen.
    exclusive: bool,
    full_screen: bool,
    /// How often in a row Windows said that it is not.
    denied: u32,
    asked_at: i64,
    /// The screen could not be copied, as on laptops where it belongs to the
    /// other graphics chip: not tried again before this.
    no_copy_until: i64,
}

impl Sources {
    /// Window capture for a window. For a screen its copy, unless the mouse
    /// pointer is wanted, which is missing there; HDR needs the copy.
    pub(super) unsafe fn open(
        device: &ID3D11Device,
        window: Option<isize>,
        monitor: Option<HMONITOR>,
        cursor: bool,
        hdr: bool,
    ) -> Self {
        let mut new = Self {
            device: device.clone(),
            window,
            monitor,
            cursor,
            hdr,
            wgc: None,
            heard_at: qpc_now_100ns(),
            lit_at: qpc_now_100ns(),
            black: BlackCheck::new(device),
            copy: None,
            exclusive: false,
            full_screen: false,
            denied: 0,
            asked_at: 0,
            no_copy_until: 0,
        };
        if window.is_some() || (cursor && !hdr) {
            new.wgc = new.capture_window();
        }
        if new.wgc.is_none() {
            let mut copy = ScreenCopy::new(device, monitor, hdr);
            if copy.open() {
                new.copy = Some(copy);
            } else {
                new.wgc = WgcCapture::of_monitor(device, monitor, cursor);
                new.copy = new.wgc.is_none().then_some(copy);
            }
        }
        new
    }

    unsafe fn capture_window(&self) -> Option<WgcCapture> {
        match self.window {
            Some(w) => WgcCapture::of_window(&self.device, w, self.cursor),
            None => WgcCapture::of_monitor(&self.device, self.monitor, self.cursor),
        }
    }

    pub(super) unsafe fn size(&self) -> Option<(u32, u32)> {
        let copied = || {
            let mode = self.copy.as_ref()?.open.as_ref()?.GetDesc().ModeDesc;
            Some((mode.Width, mode.Height))
        };
        self.wgc.as_ref().map(WgcCapture::size).or_else(copied)
    }

    pub(super) fn name(&self) -> &'static str {
        if self.copy.is_some() { "screen copy" } else { "window capture" }
    }

    /// The newest picture, if there is one since last time. `seen_any`: there
    /// has been one before.
    pub(super) unsafe fn latest<T>(
        &mut self,
        seen_any: bool,
        mut use_it: impl FnMut(&ID3D11Texture2D) -> Option<T>,
    ) -> Option<T> {
        let now = qpc_now_100ns();
        if self.copy.is_some() {
            // Never the desktop or another program instead of the game.
            let in_front = self.window.is_none_or(|w| GetForegroundWindow().0 as isize == w);
            let useless = self.copy.as_ref().is_some_and(ScreenCopy::has_given_up);
            if self.exclusive && (useless || !(in_front && self.is_full_screen(now))) {
                crate::log::info("capture", if useless { "the copy stopped working: back to window capture" } else { "full screen ended: back to window capture" });
                if useless {
                    self.no_copy_until = now + 10 * SECOND;
                }
                (self.copy, self.exclusive) = (None, false);
                self.wgc = self.capture_window();
                (self.heard_at, self.lit_at) = (now, now);
            } else if !in_front && seen_any {
                return None;
            }
        }
        if let Some(copy) = &mut self.copy {
            return copy.latest(if seen_any { 0 } else { 25 }, use_it);
        }

        let full_screen = self.is_full_screen(now);
        if !full_screen || self.black.as_mut().is_none_or(|b| b.is_black() == Some(false)) {
            self.lit_at = now;
        }
        let mut black = self.black.as_mut().filter(|_| full_screen);
        let picture = self.wgc.as_mut().and_then(|w| {
            w.latest(|src| {
                if let Some(check) = &mut black {
                    check.ask(src);
                }
                use_it(src)
            })
        });
        let picture = picture.flatten();
        if picture.is_some() {
            self.heard_at = now;
        }
        let silent = now - self.heard_at;
        let mut copy = None;
        if full_screen && silent.max(now - self.lit_at) >= SILENT && now >= self.no_copy_until {
            let mut new = ScreenCopy::new(&self.device, self.monitor, self.hdr);
            if !new.open() {
                self.no_copy_until = now + 10 * SECOND;
                return picture;
            }
            crate::log::info("capture", "the game has the screen to itself: copying the screen");
            self.exclusive = true;
            copy = Some(new);
        } else if !seen_any && silent >= SECOND {
            crate::log::warn("capture", "window capture gave nothing for 1 s: copying the screen");
        } else {
            return picture;
        }
        self.wgc = None;
        self.copy = copy.or_else(|| Some(ScreenCopy::new(&self.device, self.monitor, self.hdr)));
        picture
    }

    /// Whether the game (for a screen: any) is in front and full screen the
    /// way only Direct3D does it. Windows is asked ten times a second.
    unsafe fn is_full_screen(&mut self, now: i64) -> bool {
        if now - self.asked_at < SECOND / 10 {
            return self.full_screen;
        }
        self.asked_at = now;
        let in_front = self.window.is_none_or(|w| GetForegroundWindow().0 as isize == w);
        if SHQueryUserNotificationState().is_ok_and(|s| s == QUNS_RUNNING_D3D_FULL_SCREEN) {
            self.denied = 0;
        } else {
            self.denied += 1;
        }
        // One "no" in between does not count; another window in front does.
        self.full_screen = in_front && (self.denied == 0 || (self.full_screen && self.denied < 4));
        self.full_screen
    }
}
