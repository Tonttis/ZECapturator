//! Simple trim under the video: which audio tracks to keep, the length and
//! size of the result, and the film strip with two handles.

use super::*;
use rewarp::clip_event::EventKind;
use rewarp::ui_kit::icons;
use rewarp::ui_kit::theme::{color, radius, space, text};

pub(super) const INFO_H: f32 = 28.0;
pub(super) const STRIP_H: f32 = 56.0;
/// Height of the whole panel.
pub(super) const PANEL_H: f32 = INFO_H + space::SM + STRIP_H;
const HANDLE_W: f32 = 12.0;
/// Over everything that will not be in the result.
const CUT_SHADE: Color32 = Color32::from_black_alpha(165);
/// How close to a handle a press still grabs it.
const GRAB_PX: f32 = 16.0;
/// The dark dot behind a timeline icon, so it reads over any footage. Bigger
/// than on the player line: the strip is the roomier timeline.
const EVENT_DOT_R: f32 = 12.0;
/// The size of the timeline icon itself.
const EVENT_ICON: f32 = 17.0;
/// How close two icons may sit before they are spread apart.
const EVENT_SPACING: f32 = 30.0;
/// How close the pointer must be to an icon for its name and for a click.
const EVENT_HIT_PX: f32 = 15.0;

/// Spreads icon positions that would overlap: icons closer than `spacing` are
/// fanned out around their middle, so two moments at the same time — a kill
/// and the MVP of the round — both stay visible. The input is sorted by x.
fn fan_out(xs: &[f32], spacing: f32) -> Vec<f32> {
    let mut out = Vec::with_capacity(xs.len());
    let mut i = 0;
    while i < xs.len() {
        let mut j = i;
        while j + 1 < xs.len() && xs[j + 1] - xs[j] < spacing {
            j += 1;
        }
        let n = j - i + 1;
        let center = (xs[i] + xs[j]) / 2.0;
        for k in 0..n {
            out.push(center + (k as f32 - (n - 1) as f32 / 2.0) * spacing);
        }
        i = j + 1;
    }
    out
}

/// What a drag on the strip moves.
#[derive(Clone, Copy, PartialEq)]
enum Grab {
    Start,
    End,
    Playhead,
}

pub(super) fn render_quick_trim(ui: &mut Ui, state: &mut RewarpUiState, f: &ViewerFrame, l: &ModalLayout, panel_rect: Rect) {
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(panel_rect));
    let info = Rect::from_min_size(panel_rect.min, Vec2::new(panel_rect.width(), INFO_H));
    info_row(&mut child, state, f, l, info);
    let strip = Rect::from_min_size(Pos2::new(info.left(), info.bottom() + space::SM), Vec2::new(info.width(), STRIP_H));
    trim_strip(&mut child, state, f, l, strip);
}

/// Audio tracks on the left, "0:04 to 0:19 · 15.2s · 21.9 MB" on the right.
fn info_row(ui: &mut Ui, state: &mut RewarpUiState, f: &ViewerFrame, l: &ModalLayout, rect: Rect) {
    let ViewerFrame { clip, dur, .. } = *f;
    let span = (state.trim_end_secs - state.trim_start_secs).max(0.1);
    let size = format_file_size((clip.size_bytes as f32 * (span / dur).clamp(0.0, 1.0)).round() as u64);
    let trimmed = f.is_trimmed(state);
    let line = if trimmed {
        format!(
            "{} \u{2013} {}  \u{b7}  {span:.1}s  \u{b7}  ~{size}",
            format_m_ss(state.trim_start_secs),
            format_m_ss(state.trim_end_secs)
        )
    } else {
        tr_ui("Drag the ends to trim").to_owned()
    };
    let fg = if trimmed { color::TEXT } else { color::TEXT_DIM };
    let mut g = ui.painter().layout_no_wrap(line, text::body(), fg);
    if clean::audio_ticks_width(ui, l.audio_tracks(), &clip.game) + space::MD + g.size().x > rect.width() {
        // Many tracks: the ticks matter more than the details.
        let short = if trimmed { format!("{span:.1}s") } else { String::new() };
        g = ui.painter().layout_no_wrap(short, text::body(), fg);
    }
    let at = Pos2::new(rect.right() - g.size().x, rect.center().y - g.size().y / 2.0);
    let left = Rect::from_min_max(rect.min, Pos2::new(at.x - space::MD, rect.bottom()));
    ui.painter().galley(at, g, fg);
    let mut tracks = ui.new_child(egui::UiBuilder::new().max_rect(left).layout(Layout::left_to_right(Align::Center)));
    tracks.set_clip_rect(left.intersect(ui.clip_rect()));
    if clean::audio_ticks_width(ui, l.audio_tracks(), &clip.game) <= left.width() {
        clean::audio_track_ticks(&mut tracks, state, l.audio_tracks(), &clip.game);
        return;
    }
    egui::ScrollArea::horizontal()
        .id_salt("viewer_ticks")
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
        .show(&mut tracks, |ui| {
            ui.horizontal(|ui| clean::audio_track_ticks(ui, state, l.audio_tracks(), &clip.game));
        });
}

/// The film strip: drag an end to trim, drag elsewhere to scrub.
fn trim_strip(ui: &mut Ui, state: &mut RewarpUiState, f: &ViewerFrame, l: &ModalLayout, rect: Rect) {
    let ViewerFrame { clip, dur, .. } = *f;
    let resp = ui.interact(rect, Id::new(("trim_strip", clip.id)), Sense::click_and_drag());
    let inner = rect.shrink2(Vec2::new(HANDLE_W, 0.0));
    let x_at = |t: f32| inner.left() + (t / dur).clamp(0.0, 1.0) * inner.width();
    // The moments of the clip, laid out along the strip: icons that would
    // overlap are spread apart so every one stays visible — a kill and the MVP
    // of the same moment sit side by side, each with its own name.
    let mut timed: Vec<(EventKind, f32)> = state.open_clip_events();
    timed.sort_by(|a, b| a.1.total_cmp(&b.1));
    let xs: Vec<f32> = timed.iter().map(|(_, t)| x_at(*t)).collect();
    let placed: Vec<(EventKind, f32, f32)> = timed
        .into_iter()
        .zip(fan_out(&xs, EVENT_SPACING))
        .map(|((kind, t), x)| (kind, t, x))
        .collect();
    let icon_at = |x: f32| {
        placed
            .iter()
            .filter(|(_, _, ix)| (*ix - x).abs() <= EVENT_HIT_PX)
            .min_by(|a, b| (a.2 - x).abs().total_cmp(&(b.2 - x).abs()))
    };
    // A handle sits just outside the part it keeps.
    let start_c = |s: &RewarpUiState| x_at(s.trim_start_secs) - HANDLE_W / 2.0;
    let end_c = |s: &RewarpUiState| x_at(s.trim_end_secs) + HANDLE_W / 2.0;
    let grab_at = |s: &RewarpUiState, x: f32| {
        let (ds, de) = ((x - start_c(s)).abs(), (x - end_c(s)).abs());
        if ds <= GRAB_PX && ds <= de {
            Grab::Start
        } else if de <= GRAB_PX {
            Grab::End
        } else {
            Grab::Playhead
        }
    };

    // Fixed while dragging: what was grabbed, how far from its edge, and where
    // the playhead was (the snap target; the playhead itself follows along).
    let grab_id = resp.id.with("grab");
    if resp.drag_started() {
        if let Some(p) = ui.input(|i| i.pointer.press_origin()) {
            let g = grab_at(state, p.x);
            let offset = match g {
                Grab::Start => p.x - x_at(state.trim_start_secs),
                Grab::End => p.x - x_at(state.trim_end_secs),
                Grab::Playhead => 0.0,
            };
            ui.data_mut(|d| d.insert_temp(grab_id, (g, offset, state.player.pos_secs)));
        }
    }
    let t_at = |x: f32| ((x - inner.left()) / inner.width().max(1.0)).clamp(0.0, 1.0) * dur;
    let (grab, offset, snap_to) =
        ui.data(|d| d.get_temp::<(Grab, f32, f32)>(grab_id)).unwrap_or((Grab::Playhead, 0.0, 0.0));
    let moving = resp.dragged();
    if let Some(p) = resp.interact_pointer_pos() {
        if moving {
            let t = t_at(p.x - offset);
            let t = if grab == Grab::Playhead { t } else { snap_secs_to_playhead(t, snap_to, inner.width() / dur.max(0.001)) };
            drag_to(state, f, grab, t);
        } else if resp.clicked() {
            // A click on an icon seeks to that moment; elsewhere it seeks to
            // the clicked time. Trimming takes a drag, not a click.
            let t = icon_at(p.x).map_or_else(|| t_at(p.x), |&(_, t, _)| t);
            drag_to(state, f, Grab::Playhead, t);
        }
    }

    let (sx, ex) = (x_at(state.trim_start_secs), x_at(state.trim_end_secs));
    let p = ui.painter();
    p.rect_filled(rect, Rounding::same(radius::MD), color::RAISED);
    state.film.paint(p, inner, l.modal_thumb.as_ref(), f.now_secs);
    // The moments of the clip, as icons on the strip. They sit under the cut
    // shade, so a moment trimmed away dims with its footage.
    for (kind, _, x) in &placed {
        let center = Pos2::new(*x, rect.center().y);
        p.circle_filled(center, EVENT_DOT_R, Color32::from_black_alpha(150));
        icons::paint(p, center, super::controls::event_icon(*kind), EVENT_ICON, Color32::WHITE);
    }
    // What gets cut is dark; what stays sits in a white frame.
    for cut in [Rect::from_min_max(rect.min, Pos2::new(sx, rect.bottom())), Rect::from_min_max(Pos2::new(ex, rect.top()), rect.max)] {
        p.rect_filled(cut, Rounding::same(radius::MD), CUT_SHADE);
    }
    let frame_col = color::TEXT;
    let px = x_at(l.smooth_pos);
    for y in [rect.top(), rect.bottom() - 2.0] {
        p.rect_filled(Rect::from_min_max(Pos2::new(sx, y), Pos2::new(ex, y + 2.0)), Rounding::ZERO, frame_col);
    }
    let r = radius::MD;
    for (c, round) in [
        (start_c(state), Rounding { nw: r, sw: r, ne: 0.0, se: 0.0 }),
        (end_c(state), Rounding { nw: 0.0, sw: 0.0, ne: r, se: r }),
    ] {
        let h = Rect::from_center_size(Pos2::new(c, rect.center().y), Vec2::new(HANDLE_W, rect.height()));
        p.rect_filled(h, round, frame_col);
        p.rect_filled(Rect::from_center_size(h.center(), Vec2::new(2.0, 14.0)), Rounding::same(1.0), color::ON_PRIMARY);
    }
    for m in state.open_clip_bookmarks() {
        p.circle_filled(Pos2::new(x_at(m), rect.top() - 5.0), 3.0, color::TEXT);
    }
    // The playhead: a lime line with a cap, above everything else.
    p.rect_filled(
        Rect::from_center_size(Pos2::new(px, rect.center().y), Vec2::new(2.0, rect.height() + 4.0)),
        Rounding::same(1.0),
        color::ACCENT_DEFAULT,
    );
    p.circle_filled(Pos2::new(px, rect.top() - 3.0), 4.5, color::ACCENT_DEFAULT);
    if moving && grab != Grab::Playhead {
        let (c, t) = if grab == Grab::Start { (start_c(state), state.trim_start_secs) } else { (end_c(state), state.trim_end_secs) };
        time_bubble(ui, Pos2::new(c, rect.top() - 6.0), t);
    }
    // Hovering shows the frame under the pointer, with a thin line there — or
    // the name of a timeline icon under the pointer.
    let pretend = crate::dev::strip_hover().map(|k| Pos2::new(inner.left() + k * inner.width(), rect.center().y));
    if !moving && (resp.hovered() || pretend.is_some()) {
        if let Some(pp) = pretend.or(resp.hover_pos()).filter(|pp| grab_at(state, pp.x) == Grab::Playhead) {
            if let Some(&(kind, _, ix)) = icon_at(pp.x) {
                icon_name(ui, Pos2::new(ix, rect.top()), tr_ui(super::controls::event_label(kind)));
            } else {
                ui.painter().rect_filled(
                    Rect::from_center_size(Pos2::new(pp.x, rect.center().y), Vec2::new(1.0, rect.height() - 4.0)),
                    Rounding::ZERO,
                    Color32::from_white_alpha(150),
                );
                scrub::hover_card(ui, state, f, rect, pp.x, t_at(pp.x), 0.0);
            }
        }
    }
    let over_handle = resp.hover_pos().is_some_and(|pp| grab_at(state, pp.x) != Grab::Playhead);
    let on_handle = if moving { grab != Grab::Playhead } else { over_handle };
    resp.on_hover_cursor(if on_handle { CursorIcon::ResizeHorizontal } else { CursorIcon::PointingHand });
}

/// Moves a trim end or the playhead to `t` and shows that frame.
fn drag_to(state: &mut RewarpUiState, f: &ViewerFrame, grab: Grab, t: f32) {
    let dur = f.dur;
    let to = match grab {
        Grab::Start => {
            state.trim_start_secs = t.min((state.trim_end_secs - 0.2).max(0.0));
            state.trim_start_secs
        }
        Grab::End => {
            state.trim_end_secs = t.max((state.trim_start_secs + 0.2).min(dur));
            state.trim_end_secs
        }
        Grab::Playhead => t.clamp(state.trim_start_secs, state.trim_end_secs),
    };
    scrub::drag(state, f, to);
}

/// The exact time above a trim end while it is dragged.
fn time_bubble(ui: &Ui, bottom: Pos2, t: f32) {
    let p = ui.ctx().layer_painter(egui::LayerId::new(Order::Tooltip, Id::new("trim_time_bubble")));
    let label = scrub::exact_time(t);
    let g = p.layout_no_wrap(label, text::label(), color::TEXT);
    let r = Rect::from_min_size(bottom - Vec2::new(g.size().x / 2.0 + 8.0, g.size().y + 8.0), g.size() + Vec2::new(16.0, 8.0));
    p.rect_filled(r, Rounding::same(radius::SM), color::POPOVER);
    p.galley(r.center() - g.size() / 2.0, g, color::TEXT);
}

/// The name of a timeline icon, shown above the strip under the pointer.
fn icon_name(ui: &Ui, above: Pos2, label: &str) {
    let p = ui.ctx().layer_painter(egui::LayerId::new(Order::Tooltip, Id::new("trim_icon_name")));
    let g = p.layout_no_wrap(label.to_owned(), text::label(), color::TEXT);
    let r = Rect::from_min_size(above - Vec2::new(g.size().x / 2.0 + 8.0, g.size().y + 8.0), g.size() + Vec2::new(16.0, 8.0));
    p.rect_filled(r, Rounding::same(radius::SM), color::POPOVER);
    p.galley(r.center() - g.size() / 2.0, g, color::TEXT);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlapping_icons_are_spread_apart() {
        // A kill and the MVP of the same moment: both stay visible, side by
        // side around their shared spot.
        let laid = fan_out(&[100.0, 100.0, 300.0], 30.0);
        assert_eq!(laid, [85.0, 115.0, 300.0]);
        // Three at one spot spread evenly around it.
        let three = fan_out(&[50.0, 50.0, 50.0], 20.0);
        assert_eq!(three, [30.0, 50.0, 70.0]);
        // Icons far apart keep their place.
        let apart = fan_out(&[0.0, 100.0, 200.0], 30.0);
        assert_eq!(apart, [0.0, 100.0, 200.0]);
        // Just under the spacing counts as overlapping; just over does not.
        assert_eq!(fan_out(&[100.0, 110.0], 30.0), [90.0, 120.0]);
        assert_eq!(fan_out(&[100.0, 131.0], 30.0), [100.0, 131.0]);
    }
}
