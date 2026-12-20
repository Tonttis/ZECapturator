//! The bell and its pop-out.

use super::*;

pub(super) fn bell_button(ui: &mut Ui, state: &mut RewindUiState) -> Rect {
    let has_update = matches!(state.update_status, UpdateStatus::Available(_));
    let open = state.clean.updates_open;
    let (rect, resp) = icon_chip(ui, icons::NOTIFICATIONS, if open { color::TEXT } else { color::TEXT_MUTED }, open);
    if has_update {
        let red = if resp.hovered() { color::DANGER_HOVER } else { color::DANGER };
        ui.painter().rect_filled(rect, Rounding::same(radius::SM), red);
        icons::paint(ui.painter(), rect.center(), icons::NOTIFICATIONS, 18.0, color::TEXT_BRIGHT);
    }
    let tip = if has_update { "A new version is ready to install." } else { "Updates and activity" };
    if resp.on_hover_text(tr_ui(tip)).clicked() {
        let was = state.clean.updates_open;
        close_all(state);
        state.clean.updates_open = !was;
        state.clean.recorder_open = false;
        state.clean.clips_open = false;
    }
    rect
}

pub(super) fn updates_popout(ctx: &egui::Context, state: &mut RewindUiState, anchor: Rect) {
    let id = Id::new("clean_updates_popout");
    let close = widgets::popout(ctx, id, anchor, 360.0, |ui| {
        popout_heading(ui, "Updates");
        let current = rewind::updater::CURRENT_VERSION;
        let (title, sub) = match &state.update_status {
            UpdateStatus::Available(info) => (format!("{} {}", tr_ui("Rewind"), info.version), tr_ui("A new version is ready to install.").to_owned()),
            UpdateStatus::Downloading(info) => (format!("{} {}", tr_ui("Installing"), info.version), tr_ui("Rewind restarts when it's done.").to_owned()),
            UpdateStatus::Checking => (tr_ui("Checking for updates…").to_owned(), format!("{} {current}", tr_ui("You have"))),
            UpdateStatus::CheckFailed(e) | UpdateStatus::Error(_, e) => (tr_ui("Couldn't check for updates").to_owned(), e.clone()),
            _ => (tr_ui("You're up to date").to_owned(), format!("Rewind {current}")),
        };
        egui::Frame::none()
            .fill(color::INSET)
            .rounding(Rounding::same(radius::SM))
            .inner_margin(egui::Margin::same(space::MD))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new(title).font(text::label()).color(color::TEXT));
                ui.label(RichText::new(sub).font(text::caption()).color(color::TEXT_MUTED));
                ui.add_space(space::XS);
                match state.update_status.clone() {
                    UpdateStatus::Available(info) => {
                        if ui.add(Button::accent(tr_ui("Install update")).small()).clicked() {
                            state.start_update_install(info);
                        }
                    }
                    UpdateStatus::Checking | UpdateStatus::Downloading(_) => {}
                    _ => {
                        if ui.add(Button::secondary(tr_ui("Check now")).small()).clicked() {
                            state.trigger_update_check(true);
                        }
                    }
                }
            });
        ui.add_space(space::XS);
        popout_heading(ui, "Recent activity");
        let now = rewind::win_ffi::unix_now_secs();
        let events: Vec<_> = state.snapshot.recent_events.iter().take(5).cloned().collect();
        if events.is_empty() {
            ui.label(RichText::new(tr_ui("Nothing yet. Saved clips and exports show up here.")).font(text::caption()).color(color::TEXT_DIM));
        }
        for e in events {
            ui.horizontal(|ui| {
                let msg = widgets::fit(ui, &e.message, text::body(), ui.available_width() - 70.0);
                ui.label(RichText::new(msg).font(text::body()).color(color::TEXT));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(RichText::new(crate::state::RewindUiState::format_relative_unix(e.unix_secs.min(now))).font(text::caption()).color(color::TEXT_DIM));
                });
            });
        }
    });
    if close {
        state.clean.updates_open = false;
    }
}
