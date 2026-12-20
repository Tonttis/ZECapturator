//! The dimmed backdrop behind the windowed clip viewer: a one-off
//! screenshot of the app, shrunk and blurred into a texture.

use super::*;

/// Captures the blurred backdrop on the first frames after opening.
/// Returns true while waiting for the screenshot (nothing is drawn then).
pub(super) fn capture_blur_backdrop(state: &mut RewarpUiState, f: &ViewerFrame) -> bool {
    let ViewerFrame { ctx, now_secs, .. } = *f;
    if state.modal_fullscreen || state.modal_blur_tex.is_some() || state.is_eco_active() {
        return false;
    }
    let shot = ctx.input(|i| {
        i.raw.events.iter().find_map(|e| match e {
            egui::Event::Screenshot { image, .. } => Some(image.clone()),
            _ => None,
        })
    });
    if let Some(shot) = shot {
        state.modal_blur_tex = blurred(&shot).map(|b| ctx.load_texture("modal_blur_bg", b, TextureOptions::LINEAR));
        state.modal_opened_at = now_secs;
        return false;
    }
    let asked = *state.modal_blur_requested_at.get_or_insert_with(|| {
        ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot);
        now_secs
    });
    let waiting = now_secs - asked < 0.035;
    if waiting {
        ctx.request_repaint();
    }
    waiting
}

/// A quarter of the size, which nobody sees after blurring.
fn blurred(shot: &egui::ColorImage) -> Option<egui::ColorImage> {
    const STEP: usize = 4;
    let [w, h] = shot.size;
    let small: Vec<u8> = (0..h / STEP)
        .flat_map(|y| (0..w / STEP).map(move |x| shot.pixels[y * STEP * w + x * STEP]))
        .flat_map(|c| [c.r(), c.g(), c.b(), 255])
        .collect();
    let size = [w / STEP, h / STEP];
    let small = image::RgbaImage::from_raw(size[0] as u32, size[1] as u32, small).filter(|i| !i.is_empty())?;
    Some(egui::ColorImage::from_rgba_unmultiplied(size, image::imageops::fast_blur(&small, 1.5).as_raw()))
}

/// Paints the blurred screenshot (or a plain dim when there is none).
pub(super) fn paint_backdrop(ui: &mut Ui, state: &RewarpUiState, l: &ModalLayout) {
    let ModalLayout { screen, modal_t, .. } = *l;
    if let Some(blur_tex) = &state.modal_blur_tex {
        ui.painter().image(
            blur_tex.id(),
            screen,
            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
            white_a((255.0 * modal_t) as u8),
        );
        ui.painter().rect_filled(
            screen,
            Rounding::ZERO,
            Color32::from_rgba_unmultiplied(6, 8, 13, (150.0 * modal_t) as u8),
        );
    } else {
        ui.painter().rect_filled(
            screen,
            Rounding::ZERO,
            Color32::from_rgba_unmultiplied(6, 8, 13, (218.0 * modal_t) as u8),
        );
    }
}
