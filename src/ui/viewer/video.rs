//! The picture of the clip viewer, in the window and in fullscreen, and the
//! size the decoder is asked for.

use std::sync::atomic::Ordering;

use super::*;

/// The video with the player controls on top, as large as fits into `area`.
pub(super) fn render_video(ui: &mut Ui, state: &mut RewarpUiState, f: &ViewerFrame, l: &ModalLayout, area: Rect) {
    ui.allocate_rect(area, Sense::hover());
    let size = state.player.shape(f.clip).or_else(|| l.modal_thumb.as_ref().map(|t| t.size()));
    let (rect, nearest) = match size {
        Some(size) => fit(state, area, size, l.ppp),
        None => (area, false),
    };
    if size.is_some() {
        prepare(ui.ctx(), state, rect, nearest, l.ppp);
    }
    paint_picture(ui, state, l, rect, VIDEO_RADIUS, nearest);
    let mut over = ui.new_child(egui::UiBuilder::new().max_rect(rect));
    render_player_controls_overlay(&mut over, state, f, rect, rect, l.hud_alpha);
}

/// Where a picture of this size goes, and whether it fits pixel by pixel.
pub(super) fn fit(state: &RewarpUiState, area: Rect, [w, h]: [usize; 2], ppp: f32) -> (Rect, bool) {
    preview_fit_and_filter(area, w, h, ppp, state.snapshot.config.stretch_clips_16_9)
}

/// Draws what there is to show: the newest picture, the thumbnail until then,
/// the frame under the pointer while dragging, and "Loading".
pub(super) fn paint_picture(ui: &Ui, state: &RewarpUiState, l: &ModalLayout, rect: Rect, radius: f32, nearest: bool) {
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

/// A window being resized asks for new pictures once it rests this long.
const REST_SECS: f64 = 0.12;

/// Asks the decoder for pictures of exactly the size shown, so they are never
/// stretched, and has the one on screen drawn with the right filter.
pub(super) fn prepare(ctx: &egui::Context, state: &mut RewarpUiState, rect: Rect, nearest: bool, ppp: f32) {
    // On the way to fullscreen `rect` is where it ends up: the large picture is
    // made meanwhile. On the way back it still moves.
    let full = state.modal_fullscreen;
    if full || state.full_motion.is_none() {
        let most = if state.is_eco_active() { 1920 } else { 3840 };
        let px = |points: f32| ((points * ppp).round() as u32).clamp(64, most);
        let target = (px(rect.width()), px(rect.height()));
        let now = ctx.input(|i| i.time);
        let since = ctx.data_mut(|d| {
            let last = d.get_temp_mut_or(Id::new("video_size"), (target, now));
            if last.0 != target {
                *last = (target, now);
            }
            now - last.1
        });
        let first = state.player.target == (0, 0);
        if first || full || since >= REST_SECS {
            state.scrub.set_size(target);
            let player = &mut state.player;
            // Zero-copy pictures always have their full size.
            if let Some(decoder) = player.decoder.as_ref().filter(|_| target != player.target && !player.is_zero_copy()) {
                decoder.set_target_dims(target.0, target.1);
                player.target = target;
            }
        } else if state.player.target != target {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(REST_SECS));
        }
    }
    let player = &mut state.player;
    // One that is still too small is drawn smoothly, not in blocks.
    let nearest = nearest && player.picture_size().is_some_and(|[w, h]| (w as u32, h as u32) == player.target);
    if let Some(texture) = player.texture.as_mut().filter(|_| nearest != player.nearest) {
        player.nearest = nearest;
        if let Some(frame) = &player.frame {
            texture.set(egui::ImageData::Color(frame.clone()), texture_filter(nearest));
        }
    }
}
