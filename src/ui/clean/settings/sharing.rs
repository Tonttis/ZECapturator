//! The Fireshare page: saved clips go to the user's own Fireshare library.

use egui::{Id, Ui};
use rewarp::ui_kit::theme::color;
use rewarp::ui_kit::{Button, Toggle};

use super::kit::{self, card, divider, row};
use super::{commit, commit_soon};
use crate::state::RewarpUiState;
use crate::ui::tr_ui;

const FIELD_W: f32 = 220.0;

pub(super) fn page(ui: &mut Ui, state: &mut RewarpUiState, now: f64) {
    card(ui, "Fireshare", |ui| {
        row(
            ui,
            "Upload clips automatically",
            tr_ui("Every saved clip goes to your Fireshare library."),
            |ui| {
                if ui.add(Toggle::new(&mut state.snapshot.config.fireshare_enabled, color::ACCENT_DEFAULT)).changed() {
                    commit(state, now);
                }
            },
        );
        divider(ui);
        row(ui, "Fireshare address", tr_ui("The server that receives the clips."), |ui| {
            if text_tracked(ui, "url", &mut state.snapshot.config.fireshare_url, "https://…", false) {
                commit_soon(ui, state, now);
            }
        });
        divider(ui);
        row(ui, "Upload token", tr_ui("Create one in Fireshare under Settings → Security."), |ui| {
            if text_tracked(ui, "token", &mut state.snapshot.config.fireshare_token, "fsk_…", true) {
                commit_soon(ui, state, now);
            }
        });
        divider(ui);
        row(ui, "Folder", tr_ui("Empty: the server's default folder."), |ui| {
            if text_tracked(ui, "folder", &mut state.snapshot.config.fireshare_folder, "Server default", false) {
                commit_soon(ui, state, now);
            }
        });
        divider(ui);
        row(ui, "Check token", tr_ui("Makes sure the token and address work."), |ui| {
            if ui.add(Button::secondary(tr_ui("Check token"))).clicked() {
                state.send_async(rewarp::ipc::IpcRequest::FireshareCheckToken);
            }
        });
    });
}

/// A text field, and `true` in the frame its value differs from the one stored
/// before it (the settings are sent then, debounced by [`commit_soon`]).
fn text_tracked(ui: &mut Ui, id: &str, value: &mut String, hint: &str, password: bool) -> bool {
    let prev = Id::new(("fireshare_field_prev", id));
    let before = ui.data(|d| d.get_temp::<String>(prev));
    kit::text_field(ui, value, hint, FIELD_W, password);
    let changed = before.as_deref() != Some(value.as_str());
    ui.data_mut(|d| d.insert_temp(prev, value.clone()));
    changed
}