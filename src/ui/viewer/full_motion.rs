//! Going in and out of fullscreen. The window changes size before a frame
//! starts (see `sync_window`), so no frame is ever laid out for the wrong
//! size, and the video then grows from (or shrinks to) where it was.

use super::*;

const SECS: f32 = 0.22;
/// The most one frame moves it on. The frames around a change of the window's
/// size take long; the motion waits for them instead of jumping ahead.
const STEP_SECS: f32 = 0.018;

/// A change of size that is being shown.
pub(crate) struct FullMotion {
    /// Where the video was, in points of the window as it is now.
    from: Rect,
    /// How far it is (0-1), and when that was drawn.
    done: f32,
    drawn: Option<f64>,
    entering: bool,
}

/// Puts the OS window in or out of borderless fullscreen to match the viewer
/// (or F11). Runs before the frame and corrects its size.
pub(crate) fn sync_window(ctx: &egui::Context, state: &mut RewarpUiState, raw: &mut egui::RawInput) {
    if let Some(on) = state.want_maximized.take().filter(|_| !state.viewport_fullscreen_applied) {
        rewarp::win_ffi::set_own_window_maximized(on);
        take_size(ctx, raw);
        if let Some(v) = raw.viewports.get_mut(&raw.viewport_id) {
            v.maximized = Some(on);
        }
        ctx.request_repaint();
    }
    let viewer = state.selected_clip_id.is_some() && state.modal_fullscreen;
    let want = viewer || state.app_fullscreen;
    if state.viewport_fullscreen_applied == want {
        return;
    }
    let ppp = ctx.pixels_per_point().max(0.1);
    let before = rewarp::win_ffi::own_client_origin();
    rewarp::win_ffi::set_active_window_borderless_fullscreen(want);
    state.viewport_fullscreen_applied = want;
    let after = rewarp::win_ffi::own_client_origin();
    take_size(ctx, raw);
    let shown = ctx.data(|d| d.get_temp::<Rect>(Id::new(swap::VIDEO_RECT)));
    if let (Some(a), Some(b), Some(r), true) = (before, after, shown, state.selected_clip_id.is_some()) {
        let moved = Vec2::new((a.0 - b.0) as f32, (a.1 - b.1) as f32) / ppp;
        state.full_motion = Some(FullMotion { from: r.translate(moved), done: 0.0, drawn: None, entering: want });
    }
    ctx.request_repaint();
}

/// Lays the coming frame out for the size the window has now.
fn take_size(ctx: &egui::Context, raw: &mut egui::RawInput) {
    if let Some((w, h)) = rewarp::win_ffi::own_client_size().filter(|(w, h)| *w > 0 && *h > 0) {
        raw.screen_rect = Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(w as f32, h as f32) / ctx.pixels_per_point().max(0.1)));
    }
}

/// Where the video is now on its way to `to`, and how far along it is (0-1).
pub(super) fn step(ctx: &egui::Context, state: &mut RewarpUiState, to: Rect, now: f64) -> (Rect, f32) {
    let full = state.modal_fullscreen;
    let Some(m) = state.full_motion.as_mut().filter(|m| m.entering == full) else {
        state.full_motion = None;
        return (to, 1.0);
    };
    let since = m.drawn.replace(now).map_or(0.0, |at| (now - at) as f32);
    m.done = advance(m.done, since);
    let t = crate::dev::motion_at().unwrap_or(m.done);
    if t >= 1.0 {
        state.full_motion = None;
        // The picture may still have to be asked for in its new size.
        ctx.request_repaint();
        return (to, 1.0);
    }
    ctx.request_repaint();
    let e = ease(t);
    let at = |a: Pos2, b: Pos2| a + (b - a) * e;
    (Rect::from_min_max(at(m.from.min, to.min), at(m.from.max, to.max)), e)
}

fn advance(done: f32, since: f32) -> f32 {
    (done + since.clamp(0.0, STEP_SECS) / SECS).min(1.0)
}

/// Starts softly and ends softly, with most of the way in between.
fn ease(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How far the video moves from frame to frame.
    fn steps(frames: impl Iterator<Item = f32>) -> Vec<f32> {
        let (mut t, mut out) = (0.0, Vec::new());
        for since in frames {
            let next = advance(t, since);
            out.push(ease(next) - ease(t));
            t = next;
        }
        assert!(t >= 1.0, "ends");
        out
    }

    #[test]
    fn a_slow_frame_does_not_make_it_jump() {
        let even = steps(std::iter::repeat_n(1.0 / 60.0, 20));
        let slow = steps([0.09, 1.0 / 60.0, 0.05].into_iter().chain(std::iter::repeat_n(1.0 / 60.0, 20)));
        let most = |s: &[f32]| s.iter().copied().fold(0.0, f32::max);
        assert!(most(&even) < 0.16, "{even:?}");
        assert!(most(&slow) < 0.16, "{slow:?}");
        assert!(even[0] < 0.01 && slow[0] < 0.01, "starts softly");
    }
}
