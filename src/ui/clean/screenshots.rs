//! Screenshots page: shows the saved screenshots from the Screenshots folder.

use egui::{Ui, Vec2};
use rewarp::ui_kit::theme::{color, radius, space, text};

use crate::state::RewarpUiState;
use crate::ui::tr_ui;

pub(super) fn render(ui: &mut Ui, state: &mut RewarpUiState, now_secs: f64) {
    let _ = (state, now_secs); // TODO: load and show screenshots
    
    egui::ScrollArea::vertical()
        .id_salt("clean_screenshots_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.add_space(space::LG);
            ui.horizontal(|ui| {
                ui.add_space(space::LG);
                ui.label(
                    egui::RichText::new(tr_ui("Screenshots"))
                        .font(text::heading())
                        .color(color::TEXT)
                );
            });
            ui.add_space(space::LG);
            
            // Placeholder for now
            let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 200.0), egui::Sense::hover());
            ui.painter().rect_filled(rect, radius::MD, color::INSET);
            ui.painter().text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                tr_ui("No screenshots found"),
                text::body(),
                color::TEXT_MUTED,
            );
        });
}