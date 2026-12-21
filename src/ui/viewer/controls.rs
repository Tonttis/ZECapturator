//! Player controls over the video in the clip viewer: progress line with a
//! frame preview on hover (see `scrub`), play, mute, volume, time, speed and
//! fullscreen. The line also carries the clip's timeline: an icon per moment —
//! kill, death, flash — that clicks seek to it.

use super::*;
use rewarp::clip_event::EventKind;
use rewarp::ui_kit::theme::{color, radius, text};
use rewarp::ui_kit::{icon_button, icons, level_slider, progress_line};

/// Height of the see-through strip behind the controls.
const BAR_H: f32 = 48.0;
/// How dark the strip is (about 35% black, so the game stays visible).
const BAR_ALPHA: u8 = 90;
const ICON_BTN: f32 = 30.0;
const ICON: f32 = 18.0;
/// Strip around the progress line that reacts to the pointer.
const LINE_HIT_H: f32 = 16.0;
/// The dark dot behind a timeline icon, so it reads over any footage.
const EVENT_DOT_R: f32 = 9.0;
/// The size of the timeline icon itself.
const EVENT_ICON: f32 = 13.0;
/// How close the pointer must be to the icon for its name to show.
const EVENT_HIT_PX: f32 = 11.0;

pub(super) fn render_player_controls_overlay(
    ui: &mut Ui,
    state: &mut RewarpUiState,
    f: &ViewerFrame,
    click_rect: Rect,
    ctrl_bounds: Rect,
    hud_alpha: f32,
) {
    let dur = f.dur;
    let play_rect = Rect::from_min_max(
        click_rect.left_top(),
        Pos2::new(click_rect.right(), (ctrl_bounds.bottom() - BAR_H - LINE_HIT_H / 2.0).max(click_rect.top())),
    );
    let surface = ui.interact(play_rect, Id::new("video_surface_click"), Sense::click());
    toggle_on_press(ui, state, &surface);
    surface.on_hover_cursor(CursorIcon::PointingHand);

    // Every clip opens at normal speed; its decoder may start later.
    if let Some(dec) = &state.player.decoder {
        dec.set_rate(state.player.speed);
    }
    if hud_alpha <= 0.01 {
        return;
    }

    // The whole bar slides up from the video's bottom edge and back down.
    let eased = 1.0 - (1.0 - hud_alpha).powi(3);
    let drop = (1.0 - eased) * (BAR_H + LINE_HIT_H);
    let bar = Rect::from_min_max(Pos2::new(ctrl_bounds.left(), ctrl_bounds.bottom() - BAR_H), ctrl_bounds.right_bottom())
        .translate(Vec2::new(0.0, drop));
    let clip = ui.clip_rect();
    ui.set_clip_rect(clip.intersect(ctrl_bounds));
    let corner = if state.modal_fullscreen { 0.0 } else { VIDEO_RADIUS };
    ui.painter().rect_filled(
        bar,
        video_rounding(corner),
        Color32::from_black_alpha(BAR_ALPHA),
    );
    ui.scope(|ui| {
        scrub_line(ui, state, f, bar);
        let row = bar.shrink2(Vec2::new(12.0, (BAR_H - ICON_BTN) / 2.0));
        ui.allocate_new_ui(egui::UiBuilder::new().max_rect(row), |ui| {
            ui.horizontal_centered(|ui| buttons(ui, state, dur, state.player.speed));
        });
    });
    ui.set_clip_rect(clip);
    render_speed_menu(ui.ctx(), state);
}

/// Plays or pauses with every press on `on`, right as the button goes down. A
/// click would be lost when the pointer moves meanwhile, and the second of two
/// quick ones is a double-click.
fn toggle_on_press(ui: &Ui, state: &mut RewarpUiState, on: &Response) {
    if !on.hovered() && !on.is_pointer_button_down_on() && !on.clicked() {
        return;
    }
    let presses = ui.input(|i| presses_in(&i.events, on.rect));
    for _ in 0..presses {
        toggle_play(state);
    }
}

/// How often the main button went down in `rect`. On a busy PC several can
/// come in one frame.
fn presses_in(events: &[egui::Event], rect: Rect) -> usize {
    let press = |e: &&egui::Event| matches!(e, egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: true, .. } if rect.contains(*pos));
    events.iter().filter(press).count()
}

/// Plays or pauses. The volume goes first: it may have been muted while
/// paused, and must not be heard for a moment.
pub(super) fn toggle_play(state: &mut RewarpUiState) {
    state.player.playing = !state.player.playing;
    send_volume(state);
    if let Some(dec) = &state.player.decoder {
        dec.set_playing(state.player.playing);
    }
}

fn send_volume(state: &RewarpUiState) {
    if let Some(dec) = &state.player.decoder {
        dec.set_audio_gain(if state.player.muted { 0.0 } else { state.player.volume });
    }
}

/// What the player line covers: the part that stays after trimming, so its
/// left end is where the result starts.
fn line_range(state: &RewarpUiState, dur: f32) -> (f32, f32) {
    let from = state.trim_start_secs.clamp(0.0, dur);
    (from, state.trim_end_secs.clamp((from + 0.1).min(dur), dur))
}

/// The progress line on the top edge of the strip: a small mark at each
/// bookmark, an icon at each moment of the clip (kill, death, flash). Click or
/// drag to seek; a click near a mark or icon lands on it.
fn scrub_line(ui: &mut Ui, state: &mut RewarpUiState, f: &ViewerFrame, bar: Rect) {
    let dur = f.dur;
    let marks = state.open_clip_bookmarks();
    let events = state.open_clip_events();
    let y = bar.top();
    let hit = Rect::from_min_max(Pos2::new(bar.left(), y - LINE_HIT_H / 2.0), Pos2::new(bar.right(), y + LINE_HIT_H / 2.0));
    let resp = ui.interact(hit, Id::new("player_scrub"), Sense::click_and_drag());
    let active = resp.hovered() || resp.dragged() || resp.is_pointer_button_down_on();
    let grow = ui.ctx().animate_bool_with_time(resp.id.with("grow"), active, 0.10);

    let frac_at = |x: f32| ((x - hit.left()) / hit.width().max(1.0)).clamp(0.0, 1.0);
    let (t_min, t_max) = line_range(state, dur);
    let span = (t_max - t_min).max(0.001);
    let frac_of = |t: f32| ((t - t_min) / span).clamp(0.0, 1.0);
    let at = |t: f32| hit.left() + frac_of(t) * hit.width();
    let mut pos = state.player.pos_secs.clamp(t_min, t_max);
    let pressed = (resp.dragged() || resp.clicked() || resp.drag_started()).then(|| resp.interact_pointer_pos()).flatten();
    if let Some(p) = pressed {
        pos = t_min + frac_at(p.x) * span;
        if resp.clicked() {
            let near = span * 7.0 / hit.width().max(1.0);
            pos = marks
                .iter()
                .copied()
                .chain(events.iter().map(|(_, t)| *t))
                .find(|m| (m - pos).abs() <= near)
                .unwrap_or(pos);
        }
        pos = pos.clamp(t_min, t_max);
        state.player.pos_secs = pos;
        scrub::drag(state, f, pos);
    }
    progress_line(ui.painter(), hit.left(), hit.right(), y, frac_of(pos), grow);
    for m in marks.iter().filter(|m| (t_min..=t_max).contains(*m)) {
        let x = hit.left() + frac_of(*m) * hit.width();
        ui.painter().rect_filled(Rect::from_center_size(Pos2::new(x, y), Vec2::new(3.0, 11.0)), Rounding::same(1.5), Color32::WHITE);
    }
    // The moments of the clip, as icons on the line — only in fullscreen,
    // where there is no trim strip below the video to carry them. In the
    // windowed viewer the timeline bar below the video shows them, larger.
    if state.modal_fullscreen {
        let shown: Vec<(EventKind, f32)> = events.iter().copied().filter(|(_, t)| (t_min..=t_max).contains(t)).collect();
        for (kind, t) in &shown {
            let center = Pos2::new(at(*t), y);
            ui.painter().circle_filled(center, EVENT_DOT_R, Color32::from_black_alpha(150));
            icons::paint(ui.painter(), center, event_icon(*kind), EVENT_ICON, Color32::WHITE);
        }
        // The name of the icon under the pointer, above the line.
        if resp.hovered() && !resp.dragged() {
            if let Some(ptr) = ui.input(|i| i.pointer.hover_pos()) {
                if let Some((kind, t)) = shown.iter().find(|(_, t)| (at(*t) - ptr.x).abs() <= EVENT_HIT_PX) {
                    let label = tr_ui(event_label(*kind));
                    let g = ui.painter().layout_no_wrap(label.to_owned(), text::label(), Color32::WHITE);
                    let center = Pos2::new(at(*t), y - EVENT_DOT_R - 4.0 - g.size().y / 2.0);
                    ui.painter().rect_filled(
                        Rect::from_center_size(center, g.size() + Vec2::splat(8.0)),
                        Rounding::same(radius::SM),
                        Color32::from_black_alpha(170),
                    );
                    ui.painter().text(center, egui::Align2::CENTER_CENTER, label, text::label(), Color32::WHITE);
                }
            }
        }
    }
    if active {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    if resp.hovered() && !resp.dragged() && dur > 0.2 {
        if let Some(ptr) = ui.input(|i| i.pointer.hover_pos()) {
            scrub::hover_card(ui, state, f, hit, ptr.x, t_min + frac_at(ptr.x) * span, t_min);
        }
    }
}

/// The icon a timeline moment gets.
pub(super) fn event_icon(kind: EventKind) -> &'static str {
    match kind {
        EventKind::Kill => icons::KILL,
        EventKind::Death => icons::DEATH,
        EventKind::Flash => icons::FLASH,
        EventKind::Headshot => icons::HEADSHOT,
        EventKind::Mvp => icons::MVP,
        EventKind::Ace => icons::ACE,
        EventKind::Sniper => icons::SNIPER,
        EventKind::Knife => icons::KNIFE,
        EventKind::NoScope => icons::NOSCOPE,
        EventKind::FlashedKill => icons::FLASHED_KILL,
        EventKind::SmokedKill => icons::SMOKED_KILL,
        EventKind::ThruSmoke => icons::THRU_SMOKE,
        EventKind::Wallbang => icons::WALLBANG,
        EventKind::Jumpshot => icons::JUMPSHOT,
        EventKind::BombPlanted => icons::BOMB_PLANTED,
        EventKind::BombExploded => icons::BOMB_EXPLODED,
    }
}

/// What the icon is called, for the name above the line.
pub(super) fn event_label(kind: EventKind) -> &'static str {
    match kind {
        EventKind::Kill => "Kill",
        EventKind::Death => "Death",
        EventKind::Flash => "Flashed",
        EventKind::Headshot => "Headshot",
        EventKind::Mvp => "MVP",
        EventKind::Ace => "Ace",
        EventKind::Sniper => "Sniper kill",
        EventKind::Knife => "Knife kill",
        EventKind::NoScope => "No-scope",
        EventKind::FlashedKill => "Flashed kill",
        EventKind::SmokedKill => "Smoked kill",
        EventKind::ThruSmoke => "Through smoke",
        EventKind::Wallbang => "Wallbang",
        EventKind::Jumpshot => "Jump-shot",
        EventKind::BombPlanted => "Bomb planted",
        EventKind::BombExploded => "Bomb exploded",
    }
}

fn buttons(ui: &mut Ui, state: &mut RewarpUiState, dur: f32, speed: f32) {
    ui.spacing_mut().item_spacing.x = 6.0;
    let play = if state.player.playing { icons::PAUSE } else { icons::PLAY };
    let button = icon_button(ui, play, ICON_BTN, ICON, Color32::WHITE);
    toggle_on_press(ui, state, &button);
    let sound = if state.player.muted { icons::MUTED } else { icons::AUDIO };
    if icon_button(ui, sound, ICON_BTN, ICON, Color32::WHITE).clicked() {
        state.player.muted = !state.player.muted;
        if !state.player.muted && state.player.volume <= 0.01 {
            state.player.volume = 0.85;
        }
        send_volume(state);
    }
    volume_slider(ui, state);
    ui.add_space(4.0);
    let (from, to) = line_range(state, dur);
    let at = (state.player.pos_secs - from).clamp(0.0, to - from);
    ui.label(
        RichText::new(format!("{} / {}", format_m_ss(at), format_m_ss(to - from)))
            .font(text::label())
            .color(Color32::WHITE),
    );

    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let (fs, tip) = if state.modal_fullscreen {
            (icons::FULLSCREEN_EXIT, "Exit fullscreen (Esc)")
        } else {
            (icons::FULLSCREEN, "Fullscreen (F)")
        };
        if icon_button(ui, fs, ICON_BTN, ICON, Color32::WHITE).on_hover_text(tr_ui(tip)).clicked() {
            state.modal_fullscreen = !state.modal_fullscreen;
        }

        let open_id = Id::new(SPEED_MENU);
        let open = ui.ctx().data(|d| d.get_temp::<Pos2>(open_id)).is_some();
        let resp = speed_button(ui, speed);
        let at = resp.rect;
        if resp.on_hover_text(tr_ui("Playback speed")).clicked() {
            if open {
                ui.ctx().data_mut(|d| d.remove::<Pos2>(open_id));
            } else {
                crate::ui::clean::widgets::forget_menu(ui.ctx(), open_id.with("menu"));
                ui.ctx().data_mut(|d| d.insert_temp(open_id, at.right_top()));
            }
        }
    });
}

/// The current speed as its own button: "1x", green when it is not normal.
fn speed_button(ui: &mut Ui, speed: f32) -> Response {
    let normal = (speed - 1.0).abs() < 0.001;
    let label = if normal { "1x".to_owned() } else { speed_label(speed) };
    let fg = if normal { Color32::WHITE } else { color::ACCENT_DEFAULT };
    let g = ui.painter().layout_no_wrap(label, text::title(), fg);
    let (r, resp) = ui.allocate_exact_size(Vec2::new((g.size().x + 14.0).max(ICON_BTN + 6.0), ICON_BTN), Sense::click());
    if resp.hovered() {
        ui.painter().rect_filled(r, Rounding::same(radius::MD), color::HOVER_VEIL);
    }
    ui.painter().galley(r.center() - g.size() / 2.0, g, fg);
    resp.on_hover_cursor(CursorIcon::PointingHand)
}

fn volume_slider(ui: &mut Ui, state: &mut RewarpUiState) {
    let mut vol = if state.player.muted { 0.0 } else { state.player.volume };
    if level_slider(ui, &mut vol, Vec2::new(78.0, 20.0)) {
        state.player.volume = vol;
        state.player.muted = vol <= 0.01;
        send_volume(state);
    }
}

/// Memory key: where the open speed menu hangs.
pub(super) const SPEED_MENU: &str = "clean_player_speed_menu";
const PLAYBACK_SPEEDS: [f32; 7] = [0.25, 0.5, 0.75, 1.0, 1.25, 1.5, 2.0];

fn speed_label(s: f32) -> String {
    if (s - 1.0).abs() < 0.001 {
        tr_ui("Normal").to_owned()
    } else {
        format!("{}x", format!("{s:.2}").trim_end_matches('0').trim_end_matches('.'))
    }
}

/// The playback speed menu above its button.
fn render_speed_menu(ctx: &egui::Context, state: &mut RewarpUiState) {
    use crate::ui::clean::widgets::{menu_heading, menu_item, popup_menu, ItemKind};
    let open_id = Id::new(SPEED_MENU);
    let Some(anchor) = ctx.data(|d| d.get_temp::<Pos2>(open_id)) else {
        return;
    };
    let cur = state.player.speed;
    // Keep the controls up while the menu is open.
    if let Some(cid) = state.selected_clip_id {
        let now = ctx.input(|i| i.time);
        ctx.data_mut(|d| d.insert_temp(Id::new(("player_hud_active", cid)), now));
    }
    const W: f32 = 180.0;
    let h = 28.0 + PLAYBACK_SPEEDS.len() as f32 * 36.0 + 14.0;
    let pos = Pos2::new(anchor.x - W, anchor.y - h - 8.0);
    let mut picked = None;
    let menu_id = open_id.with("menu");
    let close = popup_menu(ctx, menu_id, pos, W, |ui| {
        menu_heading(ui, "Playback speed");
        for s in PLAYBACK_SPEEDS {
            let on = (s - cur).abs() < 0.001;
            if menu_item(ui, &speed_label(s), if on { ItemKind::Primary } else { ItemKind::Normal }, on.then_some(icons::CHECK)) {
                picked = Some(s);
            }
        }
    });
    if let Some(s) = picked {
        state.player.speed = s;
        if let Some(dec) = &state.player.decoder {
            dec.set_rate(s);
        }
    }
    if picked.is_some() || close {
        crate::ui::clean::widgets::forget_menu(ctx, menu_id);
        ctx.data_mut(|d| d.remove::<Pos2>(open_id));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs the video surface in a window without a screen and counts toggles.
    fn toggles(frames: Vec<Vec<egui::Event>>) -> usize {
        let ctx = egui::Context::default();
        let video = Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 450.0));
        let mut n = 0;
        for (i, events) in std::iter::once(vec![]).chain(frames).enumerate() {
            let raw = egui::RawInput { events, time: Some(i as f64 * 0.016), screen_rect: Some(video), ..Default::default() };
            let _ = ctx.run(raw, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let on = ui.interact(video, Id::new("video"), Sense::click());
                    if on.hovered() || on.is_pointer_button_down_on() || on.clicked() {
                        n += ui.input(|i| presses_in(&i.events, on.rect));
                    }
                });
            });
        }
        n
    }

    fn button(x: f32, pressed: bool) -> Vec<egui::Event> {
        let pos = Pos2::new(x, 200.0);
        vec![
            egui::Event::PointerMoved(pos),
            egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE },
        ]
    }

    #[test]
    fn every_press_counts() {
        let quick = (0..10).flat_map(|_| [button(200.0, true), button(200.0, false)]).collect();
        assert_eq!(toggles(quick), 10, "ten quick clicks");
        let moving = (0..10).flat_map(|n| [button(100.0 + n as f32 * 40.0, true), button(160.0 + n as f32 * 40.0, false)]).collect();
        assert_eq!(toggles(moving), 10, "with the mouse on the move");
        assert_eq!(toggles(vec![[button(200.0, true), button(200.0, false), button(200.0, true)].concat()]), 2, "all in one frame");
        assert_eq!(toggles(vec![button(900.0, true), button(900.0, false)]), 0, "beside the video");
    }
}
