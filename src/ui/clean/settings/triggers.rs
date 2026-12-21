//! The Triggers page: games that save a clip on a kill, a death or a sound.
//! Counter-Strike 2 reports its own kill and death counts; sound markers watch
//! the captured audio for a sound picked from a clip.

use egui::{Align, Id, Layout, RichText, Ui};
use rewarp::ipc::IpcRequest;
use rewarp::triggers::{CS2_GAME, TriggerRule};
use rewarp::ui_kit::theme::{color, space, text};
use rewarp::ui_kit::{close_button, modal, Button, ConfirmDialog, DialogOutcome, Toggle};

use super::kit::{self, card, divider, row};
use super::commit;
use crate::state::RewarpUiState;
use crate::ui::tr_ui;

const DD_W: f32 = 200.0;
const FIELD_W: f32 = 400.0;

pub(super) fn page(ui: &mut Ui, state: &mut RewarpUiState, now: f64) {
    cs2_card(ui, state, now);
    behavior_card(ui, state, now);
    marker_card(ui, state);
    dialogs(ui.ctx(), state);
}

fn cs2_rule(state: &RewarpUiState) -> Option<&TriggerRule> {
    state.snapshot.config.trigger_rules.iter().find(|r| r.game.eq_ignore_ascii_case(CS2_GAME))
}

/// Sets the CS2 rule, or drops it when both events are off.
fn toggle_cs2(state: &mut RewarpUiState, kill: bool, death: bool) {
    if kill || death {
        match state.snapshot.config.trigger_rules.iter_mut().find(|r| r.game.eq_ignore_ascii_case(CS2_GAME)) {
            Some(r) => {
                r.kill = kill;
                r.death = death;
            }
            None => state.snapshot.config.trigger_rules.push(TriggerRule { game: CS2_GAME.to_owned(), kill, death }),
        }
    } else {
        state.snapshot.config.trigger_rules.retain(|r| !r.game.eq_ignore_ascii_case(CS2_GAME));
    }
}

fn cs2_card(ui: &mut Ui, state: &mut RewarpUiState, now: f64) {
    card(ui, "Counter-Strike 2", |ui| {
        row(ui, "Save a clip on kills", tr_ui("When your kill count goes up, the moments before are saved."), |ui| {
            let mut on = cs2_rule(state).map(|r| r.kill).unwrap_or(false);
            if ui.add(Toggle::new(&mut on, color::ACCENT_DEFAULT)).changed() {
                let death = cs2_rule(state).map(|r| r.death).unwrap_or(false);
                toggle_cs2(state, on, death);
                commit(state, now);
            }
        });
        divider(ui);
        row(ui, "Save a clip on deaths", tr_ui("When you die, the moments before are saved."), |ui| {
            let mut on = cs2_rule(state).map(|r| r.death).unwrap_or(false);
            if ui.add(Toggle::new(&mut on, color::ACCENT_DEFAULT)).changed() {
                let kill = cs2_rule(state).map(|r| r.kill).unwrap_or(false);
                toggle_cs2(state, kill, on);
                commit(state, now);
            }
        });
        divider(ui);
        row(ui, "Game-state file", tr_ui("Counter-Strike 2 then tells ZECapturator about your kills and deaths."), |ui| {
            if ui.add(Button::secondary(tr_ui("Remove"))).clicked() {
                state.send_async(IpcRequest::TriggerRemoveCfg);
            }
            if ui.add(Button::accent(tr_ui("Install"))).clicked() {
                state.clean.confirm_install_cfg = true;
            }
        });
    });
}

fn behavior_card(ui: &mut Ui, state: &mut RewarpUiState, now: f64) {
    card(ui, "When a trigger fires", |ui| {
        let post = state.snapshot.config.trigger_post_buffer_secs;
        let posts = [(5_u32, "5 seconds"), (10, "10 seconds"), (15, "15 seconds")];
        let post_label = posts.iter().find(|(s, _)| *s == post).map_or("5 seconds", |(_, l)| l);
        row(ui, "Keep recording after a trigger", tr_ui("Seconds saved after the kill or death."), |ui| {
            kit::dropdown(ui, "trig_post", tr_ui(post_label), DD_W, DD_W, |ui| {
                let mut picked = false;
                for (secs, label) in posts {
                    if kit::option(ui, label, post == secs) {
                        state.snapshot.config.trigger_post_buffer_secs = secs;
                        commit(state, now);
                        picked = true;
                    }
                }
                picked
            });
        });
        divider(ui);
        let pre = state.snapshot.config.trigger_pre_roll_secs;
        let pres = [(3_u32, "3 seconds"), (5, "5 seconds"), (10, "10 seconds"), (15, "15 seconds")];
        let pre_label = pres.iter().find(|(s, _)| *s == pre).map_or("5 seconds", |(_, l)| l);
        row(ui, "Time before every kill", tr_ui("Seconds kept before each kill in the clip."), |ui| {
            kit::dropdown(ui, "trig_pre_roll", tr_ui(pre_label), DD_W, DD_W, |ui| {
                let mut picked = false;
                for (secs, label) in pres {
                    if kit::option(ui, label, pre == secs) {
                        state.snapshot.config.trigger_pre_roll_secs = secs;
                        commit(state, now);
                        picked = true;
                    }
                }
                picked
            });
        });
        divider(ui);
        let post_roll = state.snapshot.config.trigger_post_roll_secs;
        let post_rolls = [(3_u32, "3 seconds"), (5, "5 seconds"), (10, "10 seconds"), (15, "15 seconds")];
        let post_roll_label = post_rolls.iter().find(|(s, _)| *s == post_roll).map_or("3 seconds", |(_, l)| l);
        row(ui, "Time after every kill", tr_ui("Seconds kept after each kill in the clip."), |ui| {
            kit::dropdown(ui, "trig_post_roll", tr_ui(post_roll_label), DD_W, DD_W, |ui| {
                let mut picked = false;
                for (secs, label) in post_rolls {
                    if kit::option(ui, label, post_roll == secs) {
                        state.snapshot.config.trigger_post_roll_secs = secs;
                        commit(state, now);
                        picked = true;
                    }
                }
                picked
            });
        });
        divider(ui);
        let mut mic_spike = state.snapshot.config.trigger_mic_spike;
        row(ui, "Save a clip when your mic gets loud", tr_ui("A sudden loud moment on your microphone saves a clip."), |ui| {
            if ui.add(Toggle::new(&mut mic_spike, color::ACCENT_DEFAULT)).changed() {
                state.snapshot.config.trigger_mic_spike = mic_spike;
                commit(state, now);
            }
        });
        divider(ui);
        let cool = state.snapshot.config.trigger_cooldown_secs;
        let cools = [(10_u32, "10 seconds"), (20, "20 seconds"), (30, "30 seconds"), (60, "60 seconds")];
        let cool_label = cools.iter().find(|(s, _)| *s == cool).map_or("20 seconds", |(_, l)| l);
        row(ui, "Wait between clips", tr_ui("Minimum seconds between two trigger clips of the same game."), |ui| {
            kit::dropdown(ui, "trig_cooldown", tr_ui(cool_label), DD_W, DD_W, |ui| {
                let mut picked = false;
                for (secs, label) in cools {
                    if kit::option(ui, label, cool == secs) {
                        state.snapshot.config.trigger_cooldown_secs = secs;
                        commit(state, now);
                        picked = true;
                    }
                }
                picked
            });
        });
    });
}

fn marker_card(ui: &mut Ui, state: &mut RewarpUiState) {
    card(ui, "Sound markers", |ui| {
        ui.label(
            RichText::new(tr_ui("A short sound from one of your clips becomes a trigger. When ZECapturator hears it in a game, it saves a clip."))
                .font(kit::desc_font())
                .color(color::TEXT_MUTED),
        );
        ui.add_space(space::MD);
        let markers = state.snapshot.marker_infos.clone();
        if markers.is_empty() {
            kit::caption(ui, tr_ui("No markers yet."));
        } else {
            for m in &markers {
                kit::row(ui, &m.name, &m.game, |ui| {
                    if close_button(ui, 24.0).clicked() {
                        state.send_async(IpcRequest::TriggerRemoveMarker { game: m.game.clone(), name: m.name.clone() });
                    }
                });
                divider(ui);
            }
        }
        row(ui, "Add a marker", tr_ui("Pick a clip and the moment whose sound should trigger a clip."), |ui| {
            if ui.add(Button::secondary(tr_ui("Add from a clip"))).clicked() {
                state.clean.marker_form = Some(Default::default());
            }
        });
    });
}

fn dialogs(ctx: &egui::Context, state: &mut RewarpUiState) {
    if state.clean.confirm_install_cfg {
        let ask = ConfirmDialog::new(
            "install_cfg",
            tr_ui("Let Counter-Strike 2 talk to ZECapturator?"),
            tr_ui("ZECapturator writes a small file into your Counter-Strike 2 folder, so the game reports your kills and deaths. Nothing else changes."),
        )
        .confirm(tr_ui("Install"))
        .cancel(tr_ui("Cancel"))
        .show(ctx);
        if ask != DialogOutcome::Open {
            state.clean.confirm_install_cfg = false;
        }
        if ask == DialogOutcome::Confirmed {
            state.send_async(IpcRequest::TriggerInstallCfg);
        }
    }
    marker_dialog(ctx, state);
}

fn marker_dialog(ctx: &egui::Context, state: &mut RewarpUiState) {
    let Some(mut form) = state.clean.marker_form.take() else { return };
    let clips: Vec<(i64, String, String, String)> = state
        .snapshot
        .clips
        .iter()
        .take(50)
        .map(|c| (c.id, c.title.clone(), c.game.clone(), c.file_path.clone()))
        .collect();
    let mut go = false;
    let mut cancel = false;
    let ((), dismissed) = modal(ctx, Id::new("clean_marker_dialog"), FIELD_W + space::XL * 2.0, |ui| {
        ui.label(RichText::new(tr_ui("Add a sound marker")).font(text::heading()).color(color::TEXT));
        ui.add_space(space::SM);
        ui.label(
            RichText::new(tr_ui("Pick a clip. ZECapturator listens to the sound at the moment you choose and saves a clip when it hears it again."))
                .font(text::body())
                .color(color::TEXT_MUTED),
        );
        ui.add_space(space::MD);
        ui.label(RichText::new(tr_ui("Clip")).font(text::label()).color(color::TEXT));
        ui.add_space(space::XS);
        let current = form
            .clip_id
            .and_then(|id| clips.iter().find(|(cid, _, _, _)| *cid == id))
            .map(|(_, t, _, _)| t.clone())
            .unwrap_or_default();
        let placeholder = tr_ui("Choose a clip");
        let shown: &str = if current.is_empty() { placeholder } else { &current };
        kit::dropdown(ui, "marker_clip", shown, FIELD_W, FIELD_W, |ui| {
            let mut picked = false;
            for (id, title, _, _) in &clips {
                if kit::option(ui, title, form.clip_id == Some(*id)) {
                    form.clip_id = Some(*id);
                    picked = true;
                }
            }
            picked
        });
        ui.add_space(space::SM);
        ui.label(RichText::new(tr_ui("Name")).font(text::label()).color(color::TEXT));
        ui.add_space(space::XS);
        kit::text_field(ui, &mut form.name, "Marker name", FIELD_W, false);
        ui.add_space(space::SM);
        ui.label(RichText::new(tr_ui("Start at")).font(text::label()).color(color::TEXT));
        ui.add_space(space::XS);
        kit::text_field(ui, &mut form.start_secs, "Seconds into the clip, e.g. 12.5", FIELD_W, false);
        ui.add_space(space::MD);
        ui.horizontal(|ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                cancel = ui.add(Button::secondary(tr_ui("Cancel"))).clicked();
                go = ui.add(Button::primary(tr_ui("Add marker"))).clicked();
            });
        });
    });
    if go {
        match form.clip_id.and_then(|id| clips.iter().find(|(cid, _, _, _)| *cid == id)) {
            Some((_, _, game, path)) => {
                let start: f32 = form.start_secs.trim().parse().unwrap_or(0.0);
                state.send_async(IpcRequest::TriggerAddMarker {
                    clip_path: path.clone(),
                    start_secs: start,
                    name: form.name.trim().to_owned(),
                    game: game.clone(),
                });
            }
            None => state.clean.marker_form = Some(form),
        }
    } else if !cancel && !dismissed {
        state.clean.marker_form = Some(form);
    }
}