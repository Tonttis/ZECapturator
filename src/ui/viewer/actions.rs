//! Going to another clip from the viewer: the previous/next chevrons, and what
//! shows after the open clip was deleted.

use super::*;

pub(in crate::ui) fn delete_clip_from_modal(
    ctx: &egui::Context,
    state: &mut RewindUiState,
    clip_id: i64,
    next_clip_id: Option<i64>,
    prev_clip_id: Option<i64>,
    now_secs: f64,
) {
    state.dispatch_ipc(IpcRequest::DeleteClip { id: clip_id }, now_secs);
    let other = next_clip_id.or(prev_clip_id);
    match other.and_then(|id| state.snapshot.clips.iter().find(|c| c.id == id).cloned()) {
        Some(clip) => show(ctx, state, &clip, now_secs),
        None => state.close_clip_modal(),
    }
}

/// Goes to another clip, or asks first when there are unsaved edits.
pub(in crate::ui) fn try_nav_clip_id(
    ctx: &egui::Context,
    state: &mut RewindUiState,
    target_id: i64,
    now_secs: f64,
    has_unsaved_edits: bool,
) -> bool {
    if state.edit_discard_prompt_open || state.trim_replace_confirm.is_some() {
        return false;
    }
    if has_unsaved_edits {
        state.edit_discard_prompt_open = true;
        state.discard_then_open = Some(target_id);
        return false;
    }
    open_other_clip(ctx, state, target_id, now_secs)
}

/// Shows another clip in the open viewer, keeping fullscreen.
pub(in crate::ui) fn open_other_clip(ctx: &egui::Context, state: &mut RewindUiState, id: i64, now_secs: f64) -> bool {
    let Some(clip) = state.any_clip(id).cloned() else { return false };
    swap::begin(ctx, state, id, now_secs);
    show(ctx, state, &clip, now_secs);
    true
}

fn show(ctx: &egui::Context, state: &mut RewindUiState, clip: &ClipRecord, now_secs: f64) {
    let fullscreen = state.modal_fullscreen;
    state.open_clip_modal_with_ctx(ctx, clip, now_secs);
    state.modal_fullscreen = fullscreen;
}

const CHEVRON: Vec2 = Vec2::new(36.0, 52.0);

/// Where the arrows at the left and right edge of `screen` are.
pub(super) fn chevron_rects(screen: Rect) -> [Rect; 2] {
    [screen.left() + 14.0, screen.right() - 14.0]
        .map(|x| Rect::from_center_size(Pos2::new(x, screen.center().y), CHEVRON).intersect(screen))
}

/// The arrows to the previous and next clip.
pub(super) fn nav_chevrons(ui: &mut Ui, state: &mut RewindUiState, f: &ViewerFrame, screen: Rect, alpha: f32) {
    let targets = [(f.prev_clip_id, "Previous clip"), (f.next_clip_id, "Next clip")];
    for (forward, (rect, (target, tip))) in [false, true].into_iter().zip(chevron_rects(screen).into_iter().zip(targets)) {
        let clicked = nav_chevron(ui, rect, forward, tr_ui(tip), target.is_some(), alpha, screen);
        if let Some(id) = target.filter(|_| clicked && !f.modal_blocked) {
            try_nav_clip_id(f.ctx, state, id, f.now_secs, f.has_unsaved_edits);
        }
    }
}

fn nav_chevron(ui: &mut Ui, rect: Rect, forward: bool, tip: &str, enabled: bool, alpha: f32, screen: Rect) -> bool {
    let id = Id::new(("viewer_nav", forward));
    let resp = ui.interact(rect, id, if enabled { Sense::click() } else { Sense::hover() });
    let over = enabled && resp.hovered();
    let t = ui.ctx().animate_bool_with_time(id.with("hover"), over, 0.12);
    let ease = 1.0 - (1.0 - t) * (1.0 - t);
    let shade = if enabled { 0.80 + 0.20 * ease } else { 0.30 } * alpha;
    // The arrow leans the way it goes, and gets a push when used.
    let way = if forward { 1.0 } else { -1.0 };
    let c = rect.center() + Vec2::new(way * 2.0 * ease + swap::arrow_nudge(ui.ctx(), forward), 0.0);
    let points = [(-6.0, -11.0), (6.0, 0.0), (-6.0, 11.0)].map(|(x, y)| c + Vec2::new(x * way, y));
    let stroke = Stroke::new(2.0_f32, color::TEXT.gamma_multiply(shade));
    ui.painter().add(egui::Shape::line(points.to_vec(), stroke));
    if over && alpha > 0.05 {
        paint_tip(ui, tip, forward, c.y - 23.0, alpha, screen);
    }
    enabled && resp.on_hover_cursor(CursorIcon::PointingHand).clicked()
}

/// The name of an arrow, above it and inside the window.
fn paint_tip(ui: &Ui, tip: &str, at_right: bool, bottom: f32, alpha: f32, screen: Rect) {
    let layer = ui.ctx().layer_painter(egui::LayerId::new(Order::Tooltip, Id::new("nav_arrow_tip")));
    let text = ui.fonts(|f| f.layout_no_wrap(tip.to_owned(), FontId::proportional(12.5), Color32::WHITE));
    let size = text.size() + Vec2::new(24.0, 12.0);
    let inside = screen.shrink(8.0);
    let left = if at_right { (inside.right() - size.x).max(inside.left()) } else { inside.left() };
    let rect = Rect::from_min_size(Pos2::new(left, (bottom - size.y).max(inside.top())), size);
    layer.rect_filled(rect, Rounding::same(8.0), color::POPOVER.gamma_multiply(alpha));
    layer.galley(rect.min + Vec2::new(12.0, 6.0), text, white_a((255.0 * alpha).clamp(0.0, 255.0) as u8));
}
