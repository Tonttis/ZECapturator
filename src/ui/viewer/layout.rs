//! Size and animation of the clip viewer for this frame: the video floats as
//! large as it can over the dimmed app, its title in a box above it, and the
//! dock with the trim strip and buttons sits along the bottom edge.

use super::*;

/// The box with the title, floating above the video.
pub(super) const HEADER_H: f32 = 56.0;
pub(super) const GAP: f32 = 12.0;
/// Space around the header and video, and room for the arrows at the sides.
const TOP: f32 = 12.0;
const SIDE: f32 = 52.0;
/// Inner margins of the dock.
pub(super) const DOCK_PAD: Vec2 = Vec2::new(24.0, 14.0);
const DOCK_CHROME_H: f32 = DOCK_PAD.y * 2.0 + action_row::ROW_H;
/// How far a small clip may be scaled up to fill the window.
const MAX_UPSCALE: f32 = 1.6;

/// Geometry, animation and player status shared by the parts of the viewer.
pub(super) struct ModalLayout {
    pub(super) screen: Rect,
    pub(super) ppp: f32,
    /// Open animation, 0 to 1.
    pub(super) modal_t: f32,
    /// Playhead position before anything this frame moved it.
    pub(super) smooth_pos: f32,
    pub(super) header: Rect,
    pub(super) video: Rect,
    /// Panel along the bottom edge: trim strip or editor, then the buttons.
    pub(super) dock: Rect,
    /// Height of the trim strip and the gap under it; 0 without one.
    pub(super) panel_h: f32,
    /// Fade of the player controls.
    pub(super) hud_alpha: f32,
    /// The clip is loaded.
    pub(super) ready: bool,
    pub(super) audio_tracks: std::sync::Arc<Vec<rewarp::player::AudioTrackInfo>>,
    pub(super) modal_thumb: Option<egui::TextureHandle>,
}

impl ModalLayout {
    pub(super) fn compute(
        state: &mut RewarpUiState,
        f: &ViewerFrame,
        screen: Rect,
        modal_thumb: Option<egui::TextureHandle>,
        ready: bool,
    ) -> Self {
        let ViewerFrame { ctx, clip, now_secs, .. } = *f;
        let modal_t = ease_out_cubic(((now_secs - state.modal_opened_at) as f32 / 0.20).clamp(0.0, 1.0));
        if modal_t < 1.0 {
            ctx.request_repaint();
        }
        let smooth_pos = state.player.pos_secs;

        let ppp = ctx.pixels_per_point().max(0.1);
        // Size the pop-up from the clip itself: the first decoded frame is often
        // a low-res preview, which made the box jump on open.
        let (native_w, native_h) = state
            .player.texture
            .as_ref()
            .filter(|_| clip.width == 0)
            .map(|t| {
                let s = t.size();
                (s[0] as f32, s[1] as f32)
            })
            .filter(|(w, h)| *w >= 2.0 && *h >= 2.0)
            .unwrap_or((
                if clip.width > 0 { clip.width as f32 } else { 1920.0 },
                if clip.height > 0 { clip.height as f32 } else { 1080.0 },
            ));
        let native_pts = Vec2::new(native_w / ppp, native_h / ppp);
        let audio_tracks_arc = state.audio_tracks_cached(clip.id);
        // In a tiny or strongly zoomed window the video shrinks further before
        // the dock would cover it.
        const TINY_VIDEO_H: f32 = 48.0;
        let above = TOP + HEADER_H + GAP * 2.0;
        // Nothing to trim in the Trash.
        let panel_h = if f.trashed { 0.0 } else { trim::PANEL_H + GAP };
        let dock_h = panel_h + DOCK_CHROME_H;
        // The dock slides up from the edge while the viewer opens.
        let dock = Rect::from_min_size(
            Pos2::new(screen.left(), screen.bottom() - dock_h + (1.0 - modal_t) * 36.0),
            Vec2::new(screen.width(), dock_h),
        );
        let room = Vec2::new(
            (screen.width() - SIDE * 2.0).max(200.0),
            (screen.height() - dock_h - above).max(TINY_VIDEO_H),
        );
        let scale = (room.x / native_pts.x).min(room.y / native_pts.y).min(MAX_UPSCALE);
        let size = native_pts * scale;
        // Header and video together, centred in the space above the dock.
        let top = screen.top() + TOP + ((room.y - size.y) / 2.0).max(0.0);
        let video = Rect::from_min_size(Pos2::new(screen.center().x - size.x / 2.0, top + HEADER_H + GAP), size);
        // Portrait clips are narrow; the title needs more room than that.
        let head_w = size.x.max(520.0_f32.min(room.x));
        let header = Rect::from_min_size(Pos2::new(screen.center().x - head_w / 2.0, top), Vec2::new(head_w, HEADER_H));
        let hud_alpha = player_hud_alpha(state, f, screen, video);
        Self {
            screen,
            ppp,
            modal_t,
            smooth_pos,
            header,
            video,
            dock,
            panel_h,
            hud_alpha,
            ready,
            audio_tracks: audio_tracks_arc,
            modal_thumb,
        }
    }

    pub(super) fn audio_tracks(&self) -> &[rewarp::player::AudioTrackInfo] {
        &self.audio_tracks
    }
}

/// Fade of the player controls: shown while paused or dragging, and while
/// playing only shortly after the pointer moved over the video.
fn player_hud_alpha(
    state: &RewarpUiState,
    f: &ViewerFrame,
    screen: Rect,
    video_rect: Rect,
) -> f32 {
    let ViewerFrame { ctx, clip, now_secs, .. } = *f;
    let hud_hit_rect = if state.modal_fullscreen {
        screen
    } else {
        video_rect
    };
    let fs_nav_band = Rect::from_min_max(
        Pos2::new(screen.left(), screen.center().y - 170.0),
        Pos2::new(screen.right(), screen.center().y + 170.0),
    );
    let edge_nav_hover = state.modal_fullscreen
        && ctx.input(|i| {
            i.pointer
                .hover_pos()
                .map(|p| {
                    fs_nav_band.contains(p)
                        && (p.x < screen.left() + 150.0 || p.x > screen.right() - 150.0)
                })
                .unwrap_or(false)
        });

    let hud_id = Id::new(("player_hud_active", clip.id));
    let mut hud_last_active =
        ctx.data_mut(|d| d.get_temp::<f64>(hud_id).unwrap_or(state.modal_opened_at));
    let pointer_moved = ctx.input(|i| {
        let active = i.pointer.delta().length_sq() > 0.5
            || i.pointer.any_pressed()
            || i.pointer.any_released();
        let in_player = i
            .pointer
            .hover_pos()
            .or_else(|| i.pointer.interact_pos())
            .map(|p| hud_hit_rect.contains(p))
            .unwrap_or(false);
        active && in_player
    });
    if pointer_moved {
        hud_last_active = now_secs;
        ctx.data_mut(|d| d.insert_temp(hud_id, hud_last_active));
    }
    let hud_age = (now_secs - hud_last_active).max(0.0) as f32;
    // Like Medal, the controls show while paused or dragging the bar,
    // and while playing only when the pointer is over the video and has
    // moved in the last 2.5 s; leaving the video hides them at once.
    let pointer_in_player = ctx.input(|i| i.pointer.hover_pos().is_some_and(|p| hud_hit_rect.contains(p)));
    let scrubbing_bar = ctx.data(|d| d.get_temp::<bool>(Id::new(("player_scrub_drag", clip.id)))).unwrap_or(false);
    let hud_on =
        crate::dev::hud_pinned(ctx) || edge_nav_hover || !state.player.playing || scrubbing_bar || (pointer_in_player && hud_age < 2.5);
    if !hud_on && pointer_in_player {
        ctx.set_cursor_icon(egui::CursorIcon::None);
    }
    let hud_alpha = ctx.animate_bool_with_time(
        Id::new(("player_hud_vis", clip.id)),
        hud_on,
        0.12,
    );
    // Wake up when the idle timer runs out (only while it is counting).
    let hide_after = 2.5;
    if hud_on && hud_age < hide_after {
        ctx.request_repaint_after(std::time::Duration::from_secs_f32(
            (hide_after - hud_age).max(0.016),
        ));
    }
    if hud_alpha > 0.01 && hud_alpha < 0.99 {
        ctx.request_repaint();
    }
    hud_alpha
}
