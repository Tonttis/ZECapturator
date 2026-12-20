//! Header of the clip viewer, the top of the card: the title (click to rename) over one line of
//! clip details, and the favorite, more and close buttons.

use super::*;
use rewarp::ui_kit::theme::{color, space, text};
use rewarp::ui_kit::{close_button, icon_button, icons};

/// What the header asks the window to do.
#[derive(Default)]
pub(super) struct HeaderAction {
    pub(super) close: bool,
}

/// Memory key: the "…" menu is open.
pub(super) const MORE_MENU: &str = "viewer_more_open";
const TITLE_H: f32 = 22.0;
const BTN: f32 = 32.0;

/// The card behind title and video. It stays while one clip makes way for
/// another. Narrow videos have black at their sides, like in the library.
pub(super) fn paint_card(ui: &Ui, header: Rect, card: Rect) {
    let round = VIDEO_RADIUS;
    let shadow = Shadow { offset: Vec2::new(0.0, 12.0), blur: 48.0, spread: 0.0, color: Color32::from_black_alpha(170) };
    ui.painter().add(shadow.as_shape(card, Rounding::same(round)));
    ui.painter().rect_filled(card, Rounding::same(round), Color32::BLACK);
    ui.painter().rect_filled(header, Rounding { nw: round, ne: round, sw: 0.0, se: 0.0 }, color::SURFACE);
}

pub(super) fn render_header(ui: &mut Ui, state: &mut RewarpUiState, f: &ViewerFrame, rect: Rect, now_unix: i64) -> HeaderAction {
    let ViewerFrame { clip, now_secs, .. } = *f;
    let mut out = HeaderAction::default();
    // As far from the side as from the top.
    let rect = Rect::from_min_max(Pos2::new(rect.left() + space::LG, rect.top()), Pos2::new(rect.right() - (rect.height() - BTN) / 2.0, rect.bottom()));

    let n = if f.trashed { 1.0 } else { 3.0 };
    let btns_w = BTN * n + space::XS * (n - 1.0);
    let btns = Rect::from_center_size(
        Pos2::new(rect.right() - btns_w / 2.0, rect.center().y),
        Vec2::new(btns_w, BTN),
    );
    let left = Rect::from_min_max(rect.min, Pos2::new(btns.left() - space::LG, rect.bottom()));
    let title = Rect::from_min_size(Pos2::new(left.left(), rect.center().y - TITLE_H), Vec2::new(left.width(), TITLE_H));
    title_or_rename(ui, state, f, title);
    details_line(ui, state, f, Rect::from_min_size(title.left_bottom(), Vec2::new(left.width(), 20.0)), now_unix);

    ui.allocate_new_ui(egui::UiBuilder::new().max_rect(btns), |ui| {
        ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = space::XS;
            if f.trashed {
                out.close = close_button(ui, BTN).clicked();
                return;
            }
            let (star, star_col, tip) = if clip.favorite {
                (icons::FAVORITE, color::FAVORITE, "Remove from favorites")
            } else {
                (icons::FAVORITE_OUTLINE, color::TEXT_MUTED, "Add to favorites")
            };
            if icon_button(ui, star, BTN, 18.0, star_col).on_hover_text(tr_ui(tip)).clicked() {
                state.dispatch_ipc(IpcRequest::ToggleFavorite { id: clip.id }, now_secs);
            }
            let more = icon_button(ui, icons::MORE, BTN, 18.0, color::TEXT_MUTED);
            more_menu(ui.ctx(), state, f, &more);
            if close_button(ui, BTN).clicked() {
                out.close = true;
            }
        });
    });
    out
}

/// "Valorant · 19h ago · 1080p 60fps · 41.7 MB" with the game's icon.
fn details_line(ui: &mut Ui, state: &mut RewarpUiState, f: &ViewerFrame, rect: Rect, now_unix: i64) {
    let clip = f.clip;
    let mut x = rect.left();
    if !crate::ui::clean::is_unknown_game(&clip.game) {
        let icon = Rect::from_center_size(Pos2::new(x + 8.0, rect.center().y), Vec2::splat(16.0));
        paint_game_badge(ui, state, icon, &clip.game, color::TEXT_DIM);
        x = icon.right() + 7.0;
    }
    let quality = if clip.fps > 0 {
        format!("{} {}fps", clip.resolution_badge(), clip.fps)
    } else {
        clip.resolution_badge()
    };
    let line = [
        crate::ui::clean::game_label(&clip.game).to_owned(),
        tr_ui(&clip.relative_time(now_unix)).to_owned(),
        quality,
        format_file_size(clip.size_bytes),
    ]
    .join("  \u{b7}  ");
    let line = fit_text_width(ui.painter(), &line, text::body(), rect.right() - x);
    ui.painter().text(Pos2::new(x, rect.center().y), egui::Align2::LEFT_CENTER, line, text::body(), color::TEXT_MUTED);
}

/// The clip title. Clicking the text renames it in place: the text keeps its
/// exact spot and size. Enter or clicking away saves, Esc cancels.
fn title_or_rename(ui: &mut Ui, state: &mut RewarpUiState, f: &ViewerFrame, rect: Rect) {
    let ViewerFrame { clip, now_secs, .. } = *f;
    let font = text::title();
    // Made-up names read "Untitled" (dim), like on the cards.
    let auto = rewarp::library::is_auto_title(&clip.title, &clip.game);
    if !state.rename_editing {
        let shown = if auto { tr_ui("Untitled").to_owned() } else { friendly_clip_title(&clip.title, &clip.game) };
        let fg = if auto { color::TEXT_MUTED } else { color::TEXT };
        let shown = fit_text_width(ui.painter(), &shown, font.clone(), rect.width());
        let g = ui.painter().layout_no_wrap(shown, font, fg);
        let at = Rect::from_min_size(Pos2::new(rect.left(), rect.center().y - g.size().y / 2.0), g.size());
        ui.painter().galley(at.min, g, fg);
        if f.trashed {
            return;
        }
        let resp = ui.interact(at.expand(2.0), Id::new("viewer_title"), Sense::click());
        if resp.on_hover_cursor(CursorIcon::Text).clicked() {
            state.rename_buf = if auto { String::new() } else { clip.title.clone() };
            state.rename_editing = true;
            state.editor_rename_just_opened = true;
        }
        return;
    }
    let row_h = ui.fonts(|fo| fo.row_height(&font));
    let at = Rect::from_min_size(Pos2::new(rect.left(), rect.center().y - row_h / 2.0), Vec2::new(rect.width(), row_h));
    let first = std::mem::take(&mut state.editor_rename_just_opened);
    let resp = crate::ui::clean::widgets::name_field(ui, Id::new("viewer_title_edit"), &mut state.rename_buf, at, first);
    let enter = ui.input(|i| i.key_pressed(Key::Enter));
    let esc = ui.input(|i| i.key_pressed(Key::Escape));
    if esc || enter || (resp.lost_focus() && !first) {
        state.rename_editing = false;
        let new_name = state.rename_buf.trim().to_owned();
        if !esc && !new_name.is_empty() && new_name != clip.title.trim() {
            state.dispatch_ipc(IpcRequest::RenameClip { id: clip.id, title: new_name }, now_secs);
        }
    }
}

/// The "…" menu.
fn more_menu(ctx: &egui::Context, state: &mut RewarpUiState, f: &ViewerFrame, button: &Response) {
    use crate::ui::clean::widgets::{forget_menu, menu_item, popup_menu, ItemKind};
    let ViewerFrame { clip, now_secs, .. } = *f;
    let open_id = Id::new(MORE_MENU);
    let menu_id = open_id.with("menu");
    let mut open = ctx.data(|d| d.get_temp::<bool>(open_id)).unwrap_or(false);
    if button.clicked() {
        open = !open;
        forget_menu(ctx, menu_id);
        ctx.data_mut(|d| d.insert_temp(open_id, open));
    }
    if !open {
        return;
    }
    const W: f32 = 210.0;
    let at = Pos2::new(button.rect.right() - W, button.rect.bottom() + 4.0);
    let mut picked = false;
    let close = popup_menu(ctx, menu_id, at, W, |ui| {
        if menu_item(ui, "Open in editor", ItemKind::Primary, None) {
            crate::ui::editor::open(ctx, state, clip);
            picked = true;
        }
        if menu_item(ui, "Show in File Explorer", ItemKind::Normal, None) {
            reveal_clip_with_toast(state, &clip.file_path, now_secs);
            picked = true;
        }
    });
    if close || picked {
        forget_menu(ctx, menu_id);
        ctx.data_mut(|d| d.insert_temp(open_id, false));
    }
}
