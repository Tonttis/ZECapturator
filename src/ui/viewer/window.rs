//! The windowed clip viewer: backdrop, previous/next chevrons, the floating
//! video with its title, the dock (trim strip, buttons), and closing
//! on a click beside them.

use super::*;

/// What the user asked for in the windowed viewer this frame.
pub(super) struct WindowOutcome {
    pub(super) should_close: bool,
    pub(super) deleted: bool,
}

pub(super) fn render_windowed(state: &mut RewarpUiState, f: &ViewerFrame, l: &ModalLayout) -> WindowOutcome {
    let ViewerFrame { ctx, now_secs, .. } = *f;
    let ModalLayout { screen, modal_t, header, video, dock, panel_h, .. } = *l;
    let card = header.union(video);
    // As the frame started: a click that closes a menu must not close more.
    let covered = f.modal_blocked || menu_open(ctx, state) || state.clean.clip_menu.is_some();
    let now_unix = rewarp::win_ffi::unix_now_secs();
    let mut should_close = false;
    let mut deleted_in_modal = false;

    egui::Area::new(Id::new("clip_modal_overlay"))
        .order(Order::Foreground)
        .fixed_pos(screen.left_top())
        .show(ctx, |ui| {
            ui.set_min_size(screen.size());
            ui.set_max_size(screen.size());
            ui.set_opacity(modal_t);
            backdrop::paint_backdrop(ui, state, l);
            actions::nav_chevrons(ui, state, f, screen, 1.0);
            let (video, settled) = full_motion::step(ctx, state, video, now_secs);
            ui.scope(|ui| {
                ui.multiply_opacity(settled);
                header::paint_card(ui, header, card);
            });
            // Clips that come and go stay inside the card.
            let whole = ui.clip_rect();
            if state.swap.is_some() && settled >= 1.0 {
                ui.set_clip_rect(card);
            }
            let (shift, shown) = swap::step(ui, state, l.video, now_secs);
            let video = video.translate(shift);
            ui.scope(|ui| {
                ui.multiply_opacity(shown * settled);
                let act = header::render_header(ui, state, f, header, now_unix);
                should_close |= act.close;
            });
            ui.allocate_new_ui(egui::UiBuilder::new().max_rect(video), |ui| {
                ui.multiply_opacity(shown);
                video::render_video(ui, state, f, l, video);
            });
            ui.set_clip_rect(whole);

            ui.multiply_opacity(settled);
            paint_dock(ui, dock);
            let inner = dock.shrink2(layout::DOCK_PAD);
            let row = |top: f32, h: f32| Rect::from_min_size(Pos2::new(inner.left(), top), Vec2::new(inner.width(), h));
            if panel_h > 0.0 {
                trim::render_quick_trim(ui, state, f, l, row(inner.top(), panel_h - layout::GAP));
            }
            // A message at the bottom sits level with the buttons, or above the
            // dock when they need the whole row.
            let clear = if f.has_unsaved_edits || dock.width() < 900.0 { dock.top() - 12.0 } else { inner.bottom() + 7.0 };
            ui.data_mut(|d| d.insert_temp(Id::new(crate::ui::toast::CLEAR_BOTTOM), clear));
            let actions = row(inner.top() + panel_h, action_row::ROW_H);
            if f.trashed {
                action_row::render_trash_row(ui, state, f, actions);
            } else {
                deleted_in_modal |= action_row::render_action_row(ui, state, f, l, actions);
            }

            // The same menu as in the library.
            if let Some(at) = crate::ui::clean::widgets::right_click(ctx).filter(|at| video.contains(*at) && !f.modal_blocked) {
                crate::ui::clean::open_clip_menu(ctx, state, f.clip.id, at);
            }
            // A click beside everything closes the viewer, but not the one
            // that opened it.
            let parts = [card, dock].into_iter().chain(actions::chevron_rects(screen));
            let clicked = ctx.input(|i| i.pointer.interact_pos().filter(|_| i.pointer.primary_clicked()));
            let beside = clicked.is_some_and(|at| !parts.into_iter().any(|part| part.contains(at)));
            should_close |= beside && !covered && now_secs - state.modal_opened_at > 0.20;
        });

    crate::ui::clean::show_clip_menu(ctx, state, now_secs);
    WindowOutcome {
        should_close,
        deleted: deleted_in_modal,
    }
}

/// Fill and top edge of the dock.
fn paint_dock(ui: &mut Ui, dock: Rect) {
    ui.painter().rect_filled(dock, Rounding::ZERO, color::SURFACE);
    ui.painter().hline(dock.x_range(), dock.top(), Stroke::new(1.0_f32, color::LINE));
}
