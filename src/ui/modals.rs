//! App-wide dialogs and notices: daemon connecting overlay, required update,
//! close-to-tray notice, rename dialog, the status/undo toast and the encoder
//! capacity alert. Dialogs use `ui_kit::modal`, so they share one look.

use super::*;
use rewind::ui_kit::theme::{color, radius, space, text};
use rewind::ui_kit::{modal, Button, Toggle};

/// Two buttons on the right: secondary (left), primary (right).
/// Returns (primary clicked, secondary clicked).
fn dialog_actions(ui: &mut Ui, primary: &str, secondary: &str) -> (bool, bool) {
    let mut out = (false, false);
    ui.horizontal(|ui| {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            out.0 = ui.add(Button::primary(tr_ui(primary))).clicked();
            out.1 = ui.add(Button::secondary(tr_ui(secondary))).clicked();
        });
    });
    out
}

fn dialog_title(ui: &mut Ui, title: &str) {
    ui.label(RichText::new(title).font(text::heading()).color(color::TEXT));
}

fn dialog_body(ui: &mut Ui, body: &str) {
    ui.label(RichText::new(body).font(text::body()).color(color::TEXT_MUTED));
}

pub(in crate::ui) fn render_daemon_connecting_overlay(
    ctx: &egui::Context,
    state: &mut RewindUiState,
    now_secs: f64,
) {
    let connecting = !state.snapshot_loaded;
    if connecting {
        state.daemon_connecting_since.get_or_insert(now_secs);
    } else {
        state.daemon_connecting_since = None;
    }
    let waited = if connecting {
        now_secs - state.daemon_connecting_since.unwrap_or(now_secs)
    } else {
        0.0
    };
    let fade = ctx.animate_bool_with_time(Id::new("daemon_connecting_visible"), connecting, 0.16);
    if fade <= 0.001 {
        return;
    }

    let sub_text = if waited < 15.0 {
        tr_ui("Getting the recorder ready…")
    } else if waited < 30.0 {
        tr_ui("This takes longer than usual…")
    } else {
        tr_ui("The recorder does not start. Restarting the PC may help.")
    };
    let sweep = if waited < 15.0 { 0.9 } else { 0.55 };
    let screen = ctx.screen_rect();
    let box_rect = Rect::from_center_size(screen.center(), Vec2::new(260.0, 136.0));

    egui::Area::new(Id::new("daemon_connecting_overlay"))
        .order(Order::Foreground)
        .fixed_pos(screen.left_top())
        .show(ctx, |ui| {
            ui.set_min_size(screen.size());
            ui.set_max_size(screen.size());
            ui.set_opacity(fade);
            let _ = ui.interact(screen, Id::new("daemon_connecting_backdrop"), Sense::click_and_drag());
            ui.painter().rect_filled(screen, Rounding::ZERO, color::BG.gamma_multiply(0.85));

            ui.allocate_new_ui(egui::UiBuilder::new().max_rect(box_rect), |ui| {
                ui.vertical_centered(|ui| {
                    if let Some(tex) = &state.app_icon_texture {
                        let (ic_r, _) = ui.allocate_exact_size(Vec2::splat(30.0), Sense::hover());
                        ui.painter().image(
                            tex.id(),
                            ic_r,
                            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                            Color32::WHITE.gamma_multiply(0.6),
                        );
                        ui.add_space(space::MD);
                    }
                    ui.label(RichText::new(tr_ui("Starting Rewind")).font(text::label()).color(color::TEXT));
                    ui.add_space(space::XS);
                    let (sub_rect, _) = ui.allocate_exact_size(Vec2::new(260.0, 32.0), Sense::hover());
                    ui.allocate_new_ui(egui::UiBuilder::new().max_rect(sub_rect), |ui| {
                        ui.vertical_centered(|ui| {
                            ui.add(egui::Label::new(RichText::new(sub_text).font(text::caption()).color(color::TEXT_MUTED)).wrap());
                        });
                    });
                    ui.add_space(space::MD);

                    let (track, _) = ui.allocate_exact_size(Vec2::new(220.0, 4.0), Sense::hover());
                    ui.painter().rect_filled(track, Rounding::same(2.0), color::RAISED);
                    let phase = ((now_secs as f32) * sweep).rem_euclid(1.0);
                    let e = phase * phase * (3.0 - 2.0 * phase);
                    let band_w = track.width() * 0.35;
                    let band_x = track.left() + (-0.35 + 1.35 * e) * track.width();
                    let band = Rect::from_min_size(Pos2::new(band_x, track.top()), Vec2::new(band_w, track.height()));
                    ui.painter().with_clip_rect(track).rect_filled(band, Rounding::same(2.0), color::TEXT_MUTED);
                });
            });
        });

    if fade > 0.01 || connecting {
        ctx.request_repaint_after(std::time::Duration::from_millis(16));
    }
}

pub(in crate::ui) fn render_mandatory_update_modal(ctx: &egui::Context, state: &mut RewindUiState) {
    let (info, is_downloading, err_msg) = match &state.update_status {
        UpdateStatus::Available(info) => (info.clone(), false, None),
        UpdateStatus::Downloading(info) => (info.clone(), true, None),
        UpdateStatus::Error(info, err) => (info.clone(), false, Some(err.clone())),
        _ => return,
    };
    // Required: Esc and the backdrop don't close it.
    let ((update, releases), _) = modal(ctx, Id::new("mandatory_update"), 480.0, |ui| {
        dialog_title(ui, &format!("{} {}", tr_ui("Update to"), info.tag_name));
        ui.add_space(space::SM);
        dialog_body(ui, &format!("{} v{CURRENT_VERSION}.", tr_ui("This version is no longer supported. You have")));
        ui.add_space(space::MD);
        let notes = info.notes.trim();
        if !notes.is_empty() {
            egui::Frame::none()
                .fill(color::INSET)
                .rounding(Rounding::same(radius::MD))
                .inner_margin(Margin::symmetric(space::MD, space::SM + 2.0))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(RichText::new(truncate_text(notes, 220)).font(text::caption()).color(color::TEXT));
                });
            ui.add_space(space::SM);
        }
        if let Some(err) = err_msg {
            ui.label(RichText::new(err).font(text::caption()).color(color::DANGER));
            ui.add_space(space::SM);
        }
        ui.label(RichText::new(tr_ui("Downloads are checked against their SHA-256 digest.")).font(text::caption()).color(color::TEXT_DIM));
        ui.add_space(space::LG);
        dialog_actions(ui, if is_downloading { "Downloading…" } else { "Update now" }, "Release notes")
    });
    if update && !is_downloading {
        state.start_update_install(info.clone());
    }
    if releases {
        open_url(&info.html_url);
    }
}

pub(in crate::ui) fn render_encoder_capacity_alert(ctx: &egui::Context, state: &mut RewindUiState) {
    const ALERT_SECS: f32 = 6.5;
    let alert_id = Id::new("encoder_capacity_alert");
    let seen_id = Id::new("encoder_capacity_alert_seen");
    let hover_id = Id::new("encoder_capacity_alert_hover");
    let budget = state.snapshot.hardware.encode_budget_pixels_per_sec;
    let overloaded = budget > 0 && !state.snapshot.config.fits_encode_budget(budget);
    let signature = format!(
        "{}|{}|{}",
        state.snapshot.config.resolution.label(),
        state.snapshot.config.fps.compact_label(),
        state.snapshot.config.codec.short_name()
    );
    if !overloaded {
        ctx.data_mut(|d| {
            d.remove_temp::<(String, String, f32)>(alert_id);
            d.remove_temp::<String>(seen_id);
        });
        return;
    }
    let already_shown = ctx
        .data(|d| d.get_temp::<String>(seen_id))
        .as_deref()
        == Some(signature.as_str());
    if already_shown {
        ctx.data_mut(|d| d.remove_temp::<(String, String, f32)>(alert_id));
        return;
    }
    let (msg, mut remaining) = ctx.data_mut(|d| {
        if let Some((sig, msg, rem)) = d.get_temp::<(String, String, f32)>(alert_id) {
            if sig == signature {
                return (msg, rem);
            }
        }
        let msg = format!(
            "{} exceeds this GPU encoder's capacity — frames may drop",
            state.snapshot.config.top_bar_quality_label()
        );
        d.insert_temp(alert_id, (signature.clone(), msg.clone(), ALERT_SECS));
        (msg, ALERT_SECS)
    });
    if remaining <= 0.0 {
        ctx.data_mut(|d| {
            d.insert_temp(seen_id, signature);
            d.remove_temp::<(String, String, f32)>(alert_id);
        });
        return;
    }
    let dt = ctx.input(|i| i.stable_dt).clamp(0.0, 0.1);
    let paused = ctx.data(|d| d.get_temp::<bool>(hover_id)).unwrap_or(false);
    if !paused {
        remaining = (remaining - dt).max(0.0);
    }
    ctx.request_repaint_after(std::time::Duration::from_millis(50));

    let area = egui::Area::new(Id::new("encoder_capacity_alert_area"))
        .order(Order::Foreground)
        .constrain(false)
        .anchor(egui::Align2::CENTER_BOTTOM, Vec2::new(0.0, -66.0))
        .show(ctx, |ui| {
            egui::Frame::none()
                .fill(color::POPOVER)
                .rounding(Rounding::same(radius::MD))
                .inner_margin(Margin::symmetric(14.0, 9.0))
                .show(ui, |ui| {
                    ui.label(RichText::new(msg.clone()).font(text::caption()).color(color::TEXT));
                    ui.add_space(6.0);
                    let (bar, _) = ui.allocate_exact_size(Vec2::new(250.0, 3.0), Sense::hover());
                    ui.painter()
                        .rect_filled(bar, Rounding::same(2.0), color::RAISED);
                    let frac = (remaining / ALERT_SECS).clamp(0.0, 1.0);
                    let fill_r = Rect::from_min_size(bar.left_top(), Vec2::new(bar.width() * frac, 3.0));
                    ui.painter().rect_filled(fill_r, Rounding::same(2.0), color::WARNING);
                })
        });
    let hovered = area.response.hovered();
    ctx.data_mut(|d| d.insert_temp(hover_id, hovered));
    if !hovered {
        ctx.data_mut(|d| d.insert_temp(alert_id, (signature.clone(), msg, remaining)));
    }
    if remaining <= 0.0 {
        ctx.data_mut(|d| {
            d.insert_temp(seen_id, signature);
            d.remove_temp::<(String, String, f32)>(alert_id);
        });
    }
}

pub(in crate::ui) fn render_close_notice_modal(ctx: &egui::Context, state: &mut RewindUiState) {
    if !state.show_close_recording_notice {
        return;
    }
    let (title, body) = if state.snapshot.recording_active {
        ("Rewind is still recording", "Closing the window keeps the recording going in the tray. Stop it with your hotkey or from the tray icon.")
    } else {
        ("Rewind keeps running", "Closing the window keeps Rewind in the tray, so your hotkeys still work. Open it again from the tray icon.")
    };
    let chk_id = Id::new("dont_remind_close_chk");
    let mut dont_remind = ctx.data(|d| d.get_temp::<bool>(chk_id).unwrap_or(false));
    let ((ok, cancel), dismissed) = modal(ctx, Id::new("close_recording_notice"), 440.0, |ui| {
        dialog_title(ui, tr_ui(title));
        ui.add_space(space::SM);
        dialog_body(ui, tr_ui(body));
        ui.add_space(space::LG);
        ui.horizontal(|ui| {
            ui.add(Toggle::new(&mut dont_remind, color::ACCENT_DEFAULT));
            ui.add_space(space::XS);
            ui.label(RichText::new(tr_ui("Don't show this again")).font(text::body()).color(color::TEXT_MUTED));
        });
        ui.add_space(space::LG);
        dialog_actions(ui, "Close window", "Cancel")
    });
    ctx.data_mut(|d| d.insert_temp(chk_id, dont_remind));
    if ok {
        if dont_remind {
            state.snapshot.config.suppress_recording_close_prompt = true;
            state.push_config_update(ctx.input(|i| i.time));
        }
        state.show_close_recording_notice = false;
        state.allow_close_now = true;
        ctx.send_viewport_cmd(ViewportCommand::Close);
    } else if cancel || dismissed {
        state.show_close_recording_notice = false;
    }
}

pub(in crate::ui) fn render_rename_clip_modal(ctx: &egui::Context, state: &mut RewindUiState, now_secs: f64) {
    let Some((clip_id, mut buf)) = state.rename_modal_clip.take() else {
        return;
    };
    let field_id = Id::new("rename_clip_field");
    let just_opened = std::mem::take(&mut state.rename_modal_just_opened);
    let game = state.snapshot.clips.iter().find(|c| c.id == clip_id).map(|c| c.game.as_str()).unwrap_or("");
    if just_opened && rewind::library::is_auto_title(&buf, game) {
        // A made-up name: start from empty instead of making the user delete it.
        buf.clear();
    }
    let ((save, cancel), dismissed) = modal(ctx, Id::new("rename_clip_modal"), 420.0, |ui| {
        dialog_title(ui, tr_ui("Rename clip"));
        ui.add_space(space::MD);
        let resp = egui::Frame::none()
            .fill(color::INSET)
            .rounding(Rounding::same(radius::MD))
            .inner_margin(Margin::symmetric(space::MD, 9.0))
            .show(ui, |ui| {
                ui.add(
                    TextEdit::singleline(&mut buf)
                        .id(field_id)
                        .frame(false)
                        .desired_width(ui.available_width())
                        .hint_text(RichText::new(tr_ui("Untitled")).color(color::TEXT_DIM))
                        .font(text::body())
                        .text_color(color::TEXT),
                )
            })
            .inner;
        if just_opened {
            resp.request_focus();
        }
        let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
        ui.add_space(space::LG);
        let (save, cancel) = dialog_actions(ui, "Save", "Cancel");
        (save || enter, cancel)
    });
    if save && !buf.trim().is_empty() {
        state.dispatch_ipc(IpcRequest::RenameClip { id: clip_id, title: buf.trim().to_owned() }, now_secs);
    } else if !(save || cancel || dismissed) {
        state.rename_modal_clip = Some((clip_id, buf));
    }
}

/// Ctrl +/- zooms the window (egui's built-in shortcuts; Ctrl+0 resets).
/// Whenever the zoom changes, a small pill at the top shows the new size
/// with a Reset button, then fades out.
/// Shows the zoom notice as if the zoom had just changed (screenshots).
pub(crate) fn hold_zoom_notice(ctx: &egui::Context) {
    let now = ctx.input(|i| i.time);
    let zoom = ctx.zoom_factor();
    ctx.data_mut(|d| d.insert_temp(Id::new("zoom_indicator"), (zoom, now)));
}

pub(in crate::ui) fn render_zoom_indicator(ctx: &egui::Context) {
    const SHOW_SECS: f64 = 2.2;
    const ZOOM_H: f32 = 40.0;
    let key = Id::new("zoom_indicator");
    let zoom = ctx.zoom_factor();
    let now = ctx.input(|i| i.time);
    let (last, changed_at) = ctx.data(|d| d.get_temp::<(f32, f64)>(key)).unwrap_or((zoom, f64::NEG_INFINITY));
    let changed_at = if (zoom - last).abs() > 0.001 { now } else { changed_at };
    ctx.data_mut(|d| d.insert_temp(key, (zoom, changed_at)));
    let age = now - changed_at;
    let hovered_key = key.with("hover");
    let hovered = ctx.data(|d| d.get_temp::<bool>(hovered_key)).unwrap_or(false);
    if age > SHOW_SECS && !hovered {
        return;
    }
    let alpha = if hovered { 1.0 } else { (((SHOW_SECS - age) / 0.16) as f32).clamp(0.0, 1.0) };
    ctx.request_repaint_after(std::time::Duration::from_millis(30));
    // Level with the page title: the free strip between the top bar and the
    // page's content. Wide enough for "100%", so it never changes size.
    let font = text::label();
    let w = |s: &str, f: egui::FontId| ctx.fonts(|fo| fo.layout_no_wrap(s.to_owned(), f, color::TEXT).size().x);
    let (name, percent) = (tr_ui("Zoom"), format!("{:.0}%", zoom * 100.0));
    let (name_w, percent_w) = (w(name, font.clone()), w("100%", font.clone()));
    let reset_w = w(tr_ui("Reset"), font.clone()) + space::MD * 2.0;
    let keys_w = w("Ctrl+0", text::caption());
    let size = Vec2::new(space::LG + name_w + space::SM + percent_w + space::LG + reset_w + space::MD + keys_w + space::LG, ZOOM_H);
    let center = clean::title_line(ctx);
    let resp = egui::Area::new(key.with("area"))
        .order(Order::Tooltip)
        .fixed_pos((center - size / 2.0).round())
        .show(ctx, |ui| {
            ui.set_opacity(alpha);
            let (r, resp) = ui.allocate_exact_size(size, Sense::hover());
            let shadow = egui::epaint::Shadow { offset: Vec2::new(0.0, 6.0), blur: 20.0, spread: 0.0, color: Color32::from_black_alpha(130) };
            ui.painter().add(shadow.as_shape(r, Rounding::same(radius::MD)));
            ui.painter().rect_filled(r, Rounding::same(radius::MD), color::POPOVER);
            // Everything on one centre line.
            let y = r.center().y;
            let left = |x: f32, s: &str, f: egui::FontId, c: Color32| {
                ui.painter().text(Pos2::new(x, y), egui::Align2::LEFT_CENTER, s, f, c);
            };
            let mut x = r.left() + space::LG;
            left(x, name, font.clone(), color::TEXT_MUTED);
            x += name_w + space::SM;
            left(x, &percent, font.clone(), color::TEXT);
            x += percent_w + space::LG;
            let on = (zoom - 1.0).abs() > 0.001;
            let b = Rect::from_min_size(Pos2::new(x, y - 13.0), Vec2::new(reset_w, 26.0));
            let hit = ui.interact(b, key.with("reset"), if on { Sense::click() } else { Sense::hover() });
            ui.painter().rect_filled(b, Rounding::same(radius::SM), if on && hit.hovered() { color::GREY_BUTTON_HOVER } else { color::GREY_BUTTON });
            let fg = if on { color::TEXT } else { color::TEXT_DIM };
            ui.painter().text(b.center(), egui::Align2::CENTER_CENTER, tr_ui("Reset"), font.clone(), fg);
            left(b.right() + space::MD, "Ctrl+0", text::caption(), color::TEXT_DIM);
            if on && hit.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                ctx.set_zoom_factor(1.0);
            }
            resp
        })
        .inner;
    ctx.data_mut(|d| d.insert_temp(hovered_key, resp.contains_pointer()));
}
