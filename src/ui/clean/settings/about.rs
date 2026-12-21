//! The About page: version, updates, where to find us and who made it.

use egui::Ui;
use rewarp::ui_kit::Button;
use rewarp::updater::{open_url, CURRENT_VERSION};

use super::kit::{card, divider, row};
use crate::state::{RewarpUiState, UpdateStatus};
use crate::ui::clean::whats_new::WhatsNew;
use crate::ui::tr_ui;

/// The GitHub that publishes this build.
const PROJECT_URL: &str = "https://github.com/Tonttis/ZECapturator";

pub(super) fn updates(ui: &mut Ui, state: &mut RewarpUiState) {
    card(ui, "Updates", |ui| {
        let status = match &state.update_status {
            UpdateStatus::Idle => tr_ui("See if a newer version is out.").to_owned(),
            UpdateStatus::Checking => tr_ui("Checking GitHub releases…").to_owned(),
            UpdateStatus::UpToDate => tr_ui("You're up to date.").to_owned(),
            UpdateStatus::Available(info) => format!("{} {}", info.tag_name, tr_ui("is available.")),
            UpdateStatus::Downloading(info) => format!("{} {}…", tr_ui("Downloading"), info.tag_name),
            UpdateStatus::Error(_, err) => format!("{} {err}", tr_ui("Update failed:")),
            UpdateStatus::CheckFailed(err) => err.clone(),
        };
        let busy = matches!(state.update_status, UpdateStatus::Checking | UpdateStatus::Downloading(_));
        let offer = match &state.update_status {
            UpdateStatus::Available(info) | UpdateStatus::Error(info, _) => Some(info.clone()),
            _ => None,
        };
        let title = format!("ZECapturator v{CURRENT_VERSION}");
        row(ui, &title, &status, |ui| {
            let label = if matches!(state.update_status, UpdateStatus::Checking) { "Checking…" } else { "Check now" };
            let btn = Button::secondary(tr_ui(label));
            if ui.add_enabled(!busy, btn).clicked() {
                state.trigger_update_check(true);
            }
        });
        if let Some(info) = offer {
            divider(ui);
            let label = format!("{} {}", tr_ui("Update to"), info.tag_name);
            row(ui, &label, tr_ui("Downloads the installer and restarts ZECapturator."), |ui| {
                if ui.add(Button::primary(tr_ui("Update now"))).clicked() {
                    state.start_update_install(info.clone());
                }
            });
        }
        divider(ui);
        row(ui, "What's new", tr_ui("The latest changes."), |ui| {
            if ui.add(Button::secondary(tr_ui("Open"))).clicked() {
                state.clean.whats_new = Some(WhatsNew::all());
            }
        });
    });
}

pub(super) fn links(ui: &mut Ui) {
    card(ui, "Community", |ui| {
        link(ui, "Like ZECapturator?", "A star helps others find it.", "Star on GitHub", PROJECT_URL);
    });
}

/// With the credit the license asks for, see NOTICE.md.
pub(super) fn credits(ui: &mut Ui) {
    let page = |file: &str| format!("{PROJECT_URL}/blob/main/{file}");
    card(ui, "Credits", |ui| {
        link(ui, "Made by Tonttis", "A fork of reqonn/Rewarp.", "Source code", PROJECT_URL);
        divider(ui);
        link(ui, "License", "Free software under the GPL v3, without warranty.", "Open", &page("NOTICE.md"));
        divider(ui);
        link(ui, "Privacy", "Your clips stay on your PC.", "Open", &page("docs/PRIVACY.md"));
    });
}

fn link(ui: &mut Ui, title: &str, about: &str, button: &str, url: &str) {
    row(ui, title, tr_ui(about), |ui| {
        if ui.add(Button::secondary(tr_ui(button))).clicked() {
            open_url(url);
        }
    });
}
