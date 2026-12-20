//! The picture of the clip viewer, in the window and in fullscreen, and the
//! size the decoder is asked for.

use std::sync::atomic::Ordering;

use super::*;

/// The video with the player controls on top, as large as fits into `area`.
pub(super) fn render_video(ui: &mut Ui, state: &mut RewindUiState, f: &ViewerFrame, l: &ModalLayout, area: Rect) {
    ui.allocate_rect(area, Sense::hover());
    let size = state.player.picture_size().or_else(|| l.modal_thumb.as_ref().map(|t| t.size()));
    let (rect, nearest) = match size {
        Some(size) => fit(state, area, size, l.ppp),
        None => (area, false),
    };
    if size.is_some() {
        prepare(state, rect, nearest, l.ppp);
    }
    paint_picture(ui, state, l, rect, VIDEO_RADIUS, nearest);
    let mut over = ui.new_child(egui::UiBuilder::new().max_rect(rect));
    render_player_controls_overlay(&mut over, state, f, rect, rect, l.hud_alpha);
}

/// Where a picture of this size goes, and whether it fits pixel by pixel.
pub(super) fn fit(state: &RewindUiState, area: Rect, [w, h]: [usize; 2], ppp: f32) -> (Rect, bool) {
    preview_fit_and_filter(area, w, h, ppp, state.snapshot.config.stretch_clips_16_9)
}

/// Draws what there is to show: the newest picture, the thumbnail until then,
/// the frame under the pointer while dragging, and "Loading".
pub(super) fn paint_picture(ui: &Ui, state: &RewindUiState, l: &ModalLayout, rect: Rect, radius: f32, nearest: bool) {
    let player = &state.player;
    let rounding = Rounding::same(radius);
    let whole = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
    let image = |texture| paint_rounded_image(ui.painter(), texture, rect, rounding, whole, Color32::WHITE);
    if let Some(frame) = player.zero_copy.clone().filter(|_| player.is_zero_copy()) {
        let (works, radius) = (player.zero_copy_works.clone(), radius * l.ppp);
        ui.painter().add(gl_paint(rect, move |info, gl| {
            if !crate::gl_interop::paint_dx11_frame(gl, info, &frame, nearest, radius) {
                works.store(false, Ordering::Release);
            }
        }));
    } else if let Some(texture) = player.texture.as_ref().or(l.modal_thumb.as_ref()) {
        image(texture.id());
    } else {
        paint_empty_thumb_surface(ui.painter(), rect, rounding);
    }
    if let Some(texture) = state.scrub.overlay() {
        image(texture);
    }
    paint_player_status(ui.painter(), state, rect, l.ready);
}

/// Something drawn with OpenGL itself.
pub(super) fn gl_paint(
    rect: Rect,
    paint: impl Fn(&egui::PaintCallbackInfo, &eframe::glow::Context) + Send + Sync + 'static,
) -> egui::PaintCallback {
    let callback = eframe::egui_glow::CallbackFn::new(move |info, painter| paint(&info, painter.gl()));
    egui::PaintCallback { rect, callback: std::sync::Arc::new(callback) }
}

pub(super) fn texture_filter(nearest: bool) -> TextureOptions {
    if nearest { TextureOptions::NEAREST } else { TextureOptions::LINEAR }
}

/// Asks the decoder for pictures of the size shown, in steps of 64 pixels, and
/// has the one on screen drawn with the right filter.
pub(super) fn prepare(state: &mut RewindUiState, rect: Rect, nearest: bool, ppp: f32) {
    if state.full_motion.is_none() {
        state.scrub.set_size(rect, ppp);
        let most = if state.is_eco_active() { 1920 } else { 3840 };
        let steps = |points: f32, least: u32| ((points * ppp).ceil() as u32).next_multiple_of(64).clamp(least, most);
        let target = (steps(rect.width(), 256), steps(rect.height(), 144));
        let player = &mut state.player;
        let differs = target.0.abs_diff(player.target.0) >= 64 || target.1.abs_diff(player.target.1) >= 64;
        // Zero-copy pictures always have their full size.
        if let Some(decoder) = player.decoder.as_ref().filter(|_| differs && !player.is_zero_copy()) {
            decoder.set_target_dims(target.0, target.1);
            player.target = target;
        }
    }
    let player = &mut state.player;
    if let Some(texture) = player.texture.as_mut().filter(|_| nearest != player.nearest) {
        player.nearest = nearest;
        if let Some(frame) = &player.frame {
            texture.set(egui::ImageData::Color(frame.clone()), texture_filter(nearest));
        }
    }
}
