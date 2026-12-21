//! Screenshots page: the pictures saved during play, shown exactly like the
//! library's clip cards — same styling, sizing, selection and right-click
//! menus. The list and its small pictures are made on a background thread;
//! only the rows in view are laid out.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{SystemTime, UNIX_EPOCH};

use egui::{
    Align, Align2, Color32, CursorIcon, Id, Key, Layout, Pos2, Rect, RichText, Rounding, Sense,
    Stroke, TextureHandle, TextureOptions, Ui, Vec2,
};
use rewarp::ui_kit::icons;
use rewarp::ui_kit::theme::{color, radius, space, text};
use rewarp::ui_kit::{close_button, Button};

use super::library::{dropdown, filter_button, open_dropdown, style_toggle, CARD_GAP, INFO_H};
use super::selection;
use super::widgets::{self, menu_divider, menu_heading, menu_item, ItemKind};
use crate::state::RewarpUiState;
use crate::ui::tr_ui;

/// Most pictures the page keeps.
const MOST: usize = 500;

/// How the pictures are ordered.
#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum ShotSort {
    #[default]
    Newest,
    Oldest,
    Name,
}

impl ShotSort {
    pub const ALL: [ShotSort; 3] = [ShotSort::Newest, ShotSort::Oldest, ShotSort::Name];

    pub fn label(self) -> &'static str {
        match self {
            ShotSort::Newest => "Newest",
            ShotSort::Oldest => "Oldest",
            ShotSort::Name => "Name",
        }
    }
}

struct Shot {
    path: PathBuf,
    pic: TextureHandle,
    bytes: u64,
    /// When the file was last changed, in unix seconds.
    at_unix: i64,
}

pub struct Page {
    /// The clips folder the list belongs to.
    folder: String,
    /// A scan runs in the background.
    scanning: bool,
    rx: Option<Receiver<(PathBuf, egui::ColorImage, u64, i64)>>,
    files: Vec<Shot>,
    /// The chosen pictures.
    selected: Vec<PathBuf>,
    /// Where a Shift range starts, in the ordered list.
    anchor: Option<usize>,
    /// A picture right-clicked, and where.
    menu: Option<(PathBuf, Pos2)>,
    /// Empty page space right-clicked.
    panel_menu: Option<Pos2>,
    sort: ShotSort,
    /// The pictures in order, and what that order was worked out for.
    order: Vec<usize>,
    order_of: (ShotSort, usize),
}

impl Default for Page {
    fn default() -> Self {
        Self {
            folder: String::new(),
            scanning: false,
            rx: None,
            files: Vec::new(),
            selected: Vec::new(),
            anchor: None,
            menu: None,
            panel_menu: None,
            sort: ShotSort::default(),
            order: Vec::new(),
            order_of: (ShotSort::Newest, 0),
        }
    }
}

impl Page {
    /// Lists the Screenshots folder and sends its pictures one by one. Only
    /// starts again when the folder changed or `force`.
    fn scan(&mut self, ctx: &egui::Context, clips: &str, force: bool) {
        if !force && self.folder == clips {
            return;
        }
        self.folder = clips.to_owned();
        self.files.clear();
        self.selected.clear();
        self.scanning = true;
        let (tx, rx) = mpsc::channel();
        let dir = Path::new(clips).join("Screenshots");
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let mut files: Vec<(Option<SystemTime>, PathBuf, u64)> = std::fs::read_dir(&dir)
                .into_iter()
                .flatten()
                .flatten()
                .map(|f| {
                    let meta = f.metadata().ok();
                    (
                        meta.as_ref().and_then(|m| m.modified().ok()),
                        f.path(),
                        meta.map(|m| m.len()).unwrap_or(0),
                    )
                })
                .filter(|f| rewarp::editor::media::is_picture(&f.1))
                .collect();
            files.sort_by(|a, b| b.0.cmp(&a.0));
            for (mtime, path, bytes) in files.into_iter().take(MOST) {
                let Some(img) = image::open(&path).ok().map(|i| i.thumbnail(420, 420).to_rgba8()) else { continue };
                let img = egui::ColorImage::from_rgba_unmultiplied([img.width() as usize, img.height() as usize], img.as_raw());
                let unix = mtime
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map(|d| d.as_secs() as i64)
                    .unwrap_or(0);
                // The window was closed.
                if tx.send((path, img, bytes, unix)).is_err() {
                    return;
                }
                ctx.request_repaint();
            }
        });
        self.rx = Some(rx);
    }

    /// Takes the pictures that arrived, as textures.
    fn take(&mut self, ctx: &egui::Context) {
        let mut done = false;
        while !done {
            let Some(rx) = self.rx.as_ref() else { return };
            match rx.try_recv() {
                Ok((path, img, bytes, unix)) => {
                    let pic = ctx.load_texture("screenshot", img, TextureOptions::LINEAR);
                    self.files.push(Shot { path, pic, bytes, at_unix: unix });
                }
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => done = true,
            }
        }
        self.rx = None;
        self.scanning = false;
    }

    /// The pictures in order, worked out only when the order or the list
    /// changed.
    fn rebuild_order(&mut self) {
        let now = (self.sort, self.files.len());
        if self.order_of == now && !self.order.is_empty() {
            return;
        }
        let mut order: Vec<usize> = (0..self.files.len()).collect();
        match self.sort {
            ShotSort::Newest => {}
            ShotSort::Oldest => order.reverse(),
            ShotSort::Name => {
                let stem = |i: usize| {
                    self.files[i]
                        .path
                        .file_stem()
                        .map(|s| s.to_string_lossy().to_lowercase())
                        .unwrap_or_default()
                };
                order.sort_by(|a, b| stem(*a).cmp(&stem(*b)));
            }
        }
        self.order = order;
        self.order_of = now;
    }

    fn clear(&mut self) {
        self.selected.clear();
        self.anchor = None;
    }

    fn select_all(&mut self) {
        self.selected = self.files.iter().map(|s| s.path.clone()).collect();
        self.anchor = None;
    }
}

pub(super) fn render(ui: &mut Ui, state: &mut RewarpUiState, now: f64, blocked: bool) {
    let clips = state.snapshot.config.clips_folder.clone();
    let ctx = ui.ctx().clone();
    state.clean.shots.scan(&ctx, &clips, false);
    state.clean.shots.take(&ctx);

    // Clicks on empty page space land here; widgets added later win their own.
    let page_bg = ui.interact(ui.max_rect(), Id::new("clean_shots_page_bg"), Sense::click());

    widgets::above_scroll(ui, |ui| header(ui, state, &clips, &ctx));

    widgets::page_scroll(ui, "clean_screenshots_scroll", |ui| {
        if state.clean.shots.files.is_empty() {
            if !state.clean.shots.scanning {
                empty(ui);
            }
        } else {
            grid(ui, state, blocked);
        }
        ui.add_space(space::XXL);
    });

    if page_bg.secondary_clicked() {
        widgets::forget_menu(ui.ctx(), Id::new("clean_shots_panel_menu"));
        state.clean.shots.panel_menu = ui.ctx().pointer_interact_pos();
    }
    render_menus(ui.ctx(), state, now);
    selection_bar(ui.ctx(), state, now, blocked);
}

fn header(ui: &mut Ui, state: &mut RewarpUiState, clips: &str, ctx: &egui::Context) {
    let count = state.clean.shots.files.len();
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.label(RichText::new(tr_ui("Screenshots")).font(text::heading()).color(color::TEXT));
            ui.label(
                RichText::new(format!("{count} {}", tr_ui(if count == 1 { "screenshot" } else { "screenshots" })))
                    .font(text::body())
                    .color(color::TEXT_MUTED),
            );
        });
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = space::SM;
            style_toggle(ui, state);
            sort_button(ui, state);
            let dir = Path::new(clips).join("Screenshots");
            if ui.add(Button::secondary(tr_ui("Open folder")).icon(icons::FOLDER_OPEN)).clicked() {
                rewarp::win_ffi::reveal_in_explorer(&dir.to_string_lossy());
            }
            if ui.add(Button::secondary(tr_ui("Refresh")).icon(icons::RESTORE)).clicked() {
                state.clean.shots.scan(ctx, clips, true);
            }
        });
    });
    ui.add_space(space::LG);
}

fn sort_button(ui: &mut Ui, state: &mut RewarpUiState) {
    let resp = filter_button(ui, tr_ui(state.clean.shots.sort.label()), false);
    if resp.clicked() {
        open_dropdown(ui, "clean_shots_sort_menu");
    }
    let items: Vec<(ShotSort, String, bool)> = ShotSort::ALL
        .into_iter()
        .map(|s| (s, tr_ui(s.label()).to_owned(), s == state.clean.shots.sort))
        .collect();
    if let Some(s) = dropdown(ui, "clean_shots_sort_menu", resp.rect, 160.0, &items) {
        state.clean.shots.sort = s;
    }
}

fn empty(ui: &mut Ui) {
    ui.add_space(space::XXL);
    ui.vertical_centered(|ui| {
        icons::paint(ui.painter(), ui.cursor().center_top() + Vec2::new(0.0, 20.0), icons::CAMERA, 36.0, color::TEXT_DIM);
        ui.add_space(space::XL);
        ui.label(RichText::new(tr_ui("No screenshots found")).font(text::title()).color(color::TEXT));
    });
}

/// What a card asked for.
enum Act {
    Open(PathBuf),
    Select { idx: usize, toggle: bool, shift: bool },
    Trash(PathBuf),
    Menu(PathBuf, Pos2),
}

/// Grid of cards, virtualised: only visible rows are laid out. Sizing is the
/// library's: four per row, eight when compact, cards never below 200 (120).
fn grid(ui: &mut Ui, state: &mut RewarpUiState, blocked: bool) {
    let compact = state.clean.compact;
    state.clean.shots.rebuild_order();
    let order = state.clean.shots.order.clone();
    let avail = ui.available_width();
    let wanted = if compact { 8 } else { 4 };
    let min_card = if compact { 120.0 } else { 200.0 };
    let fit = ((avail + CARD_GAP) / (min_card + CARD_GAP)).floor().max(2.0) as usize;
    let cols = wanted.min(fit);
    let card_w = (avail - CARD_GAP * (cols - 1) as f32) / cols as f32;
    let thumb_h = (card_w * 9.0 / 16.0).round();
    let row_h = thumb_h + INFO_H + CARD_GAP;
    let rows = order.len().div_ceil(cols);

    let start_y = ui.cursor().top();
    let clip_r = ui.clip_rect();
    let first = (((clip_r.top() - start_y) / row_h).floor().max(0.0) as usize).min(rows);
    let last = (((clip_r.bottom() - start_y) / row_h).ceil().max(0.0) as usize).min(rows);

    let typing = ui.ctx().wants_keyboard_input();
    let (ctrl, shift) = ui.input(|i| (i.modifiers.command && !typing, i.modifiers.shift && !typing));

    // Keys, like on the library: Esc clears, Ctrl+A takes all, Delete removes,
    // Enter opens the one selected.
    if !typing && !blocked {
        let esc = ui.input(|i| i.key_pressed(Key::Escape));
        let all = ui.input(|i| i.modifiers.command && i.key_pressed(Key::A));
        let del = ui.input(|i| i.key_pressed(Key::Delete));
        let enter = ui.input(|i| i.key_pressed(Key::Enter) && !i.modifiers.any());
        let page = &mut state.clean.shots;
        if esc && !page.selected.is_empty() {
            page.clear();
        } else if all {
            page.select_all();
        } else if del && !page.selected.is_empty() {
            let paths = page.selected.clone();
            delete(&paths, page);
        } else if enter && page.selected.len() == 1 {
            if let Some(path) = page.selected.first().cloned() {
                rewarp::win_ffi::open_file(&path.to_string_lossy());
            }
        }
    }

    let mut any_card_clicked = false;
    ui.allocate_space(Vec2::new(avail, first as f32 * row_h));
    for row in first..last {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = CARD_GAP;
            for col in 0..cols {
                let pos = row * cols + col;
                let page = &mut state.clean.shots;
                let Some(&at) = order.get(pos) else { break };
                let Some(shot) = page.files.get(at) else { break };
                let selected = page.selected.iter().any(|p| *p == shot.path);
                let mode = selected || !page.selected.is_empty() || (ui.input(|i| i.focused) && (ctrl || shift));
                if let Some(act) = shot_card(ui, shot, pos, card_w, thumb_h, ctrl, shift, selected, mode) {
                    any_card_clicked = true;
                    match act {
                        Act::Open(path) => {
                            page.menu = None;
                            widgets::forget_menu(ui.ctx(), Id::new("clean_shots_menu"));
                            rewarp::win_ffi::open_file(&path.to_string_lossy());
                        }
                        Act::Select { idx, toggle, shift } => {
                            select_click(page, &order, idx, toggle, shift);
                        }
                        Act::Trash(path) => {
                            delete(&[path], page);
                        }
                        Act::Menu(path, at) => {
                            if !selected {
                                page.clear();
                            }
                            widgets::forget_menu(ui.ctx(), Id::new("clean_shots_menu"));
                            page.menu = Some((path, at));
                        }
                    }
                }
            }
        });
        ui.add_space(CARD_GAP);
    }
    ui.allocate_space(Vec2::new(avail, rows.saturating_sub(last) as f32 * row_h));

    // A click on empty space clears the selection, like on the library.
    if !state.clean.shots.selected.is_empty() && !any_card_clicked && ui.input(|i| i.pointer.primary_clicked()) {
        let over_bar = ui
            .ctx()
            .data(|d| d.get_temp::<Rect>(Id::new("clean_shots_bar_rect")))
            .zip(ui.ctx().pointer_interact_pos())
            .is_some_and(|(r, p)| r.contains(p));
        let inside = ui.ctx().pointer_interact_pos().is_some_and(|p| ui.clip_rect().contains(p));
        if inside && !over_bar {
            state.clean.shots.clear();
        }
    }
}

/// One picture as a card, drawn like a clip card: thumbnail over an info
/// panel, select box and trash chip on hover, lime edge when selected.
#[allow(clippy::too_many_arguments)]
fn shot_card(
    ui: &mut Ui,
    shot: &Shot,
    pos: usize,
    card_w: f32,
    thumb_h: f32,
    ctrl: bool,
    shift: bool,
    selected: bool,
    selection_mode: bool,
) -> Option<Act> {
    let (card, _) = ui.allocate_exact_size(Vec2::new(card_w, thumb_h + INFO_H), Sense::click());
    let resp = ui.interact(card, Id::new(("clean_shot_card", &shot.path)), Sense::click());
    let hovered = ui.rect_contains_pointer(card);
    let hover_t = ui.ctx().animate_bool_with_time(resp.id, hovered, 0.12);
    let thumb = Rect::from_min_size(card.min, Vec2::new(card_w, thumb_h));
    // One box: the thumbnail (rounded on top) joined to the info panel.
    let round = Rounding { nw: radius::MD, ne: radius::MD, sw: 0.0, se: 0.0 };
    let p = ui.painter().clone();
    // The card keeps its colour on hover (a thin edge shows hover instead).
    p.rect_filled(card, Rounding::same(radius::MD), color::SURFACE);
    crate::art::paint_rounded_image(
        &p,
        shot.pic.id(),
        thumb,
        round,
        Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
        Color32::WHITE,
    );
    // Selection mode: the pictures that are not selected are dimmed.
    let dim = if selection_mode && !selected {
        ui.ctx().animate_value_with_time(Id::new(("clean_shot_dim", &shot.path)), if hovered { 35.0 } else { 75.0 }, 0.12) as u8
    } else {
        0
    };
    if dim > 0 {
        p.rect_filled(thumb, round, Color32::from_black_alpha(dim));
    }

    // Select box: no background, just a clean outlined box (filled lime with a
    // tick when selected). A faint shadow keeps it readable.
    let tick_hit = Rect::from_min_size(thumb.min + Vec2::splat(6.0), Vec2::splat(32.0));
    let tick = Rect::from_center_size(tick_hit.center(), Vec2::splat(22.0));
    let tick_resp = ui.interact(tick_hit, Id::new(("clean_shot_tick", &shot.path)), Sense::click());
    if hovered || selection_mode || tick_resp.hovered() {
        let r = Rounding::same(6.0);
        if selected {
            p.rect_filled(tick, r, color::ACCENT_DEFAULT);
            icons::paint(&p, tick.center(), icons::CHECK, 15.0, color::ON_PRIMARY);
        } else {
            p.rect_stroke(tick.translate(Vec2::new(0.0, 1.0)), r, Stroke::new(2.0_f32, Color32::from_black_alpha(110)));
            let a = if tick_resp.hovered() { 255 } else { 215 };
            p.rect_stroke(tick, r, Stroke::new(2.0_f32, Color32::from_white_alpha(a)));
        }
    }
    // Trash chip where the library shows the star: no background, a soft
    // shadow keeps it readable, red once hovered.
    let chip = Rect::from_min_size(Pos2::new(thumb.right() - 38.0, thumb.top() + 6.0), Vec2::splat(32.0));
    let chip_resp = ui.interact(chip, Id::new(("clean_shot_trash", &shot.path)), Sense::click());
    if hovered || chip_resp.hovered() {
        icons::paint(&p, chip.center() + Vec2::new(0.0, 1.0), icons::TRASH, 21.0, Color32::from_black_alpha(120));
        let fg = if chip_resp.hovered() { color::DANGER } else { Color32::from_white_alpha(220) };
        icons::paint(&p, chip.center(), icons::TRASH, 21.0, fg);
    }

    // Info panel: the name, then when and how big.
    let pad = 12.0;
    let title_rect = Rect::from_min_size(Pos2::new(card.left() + pad - 4.0, thumb.bottom() + 9.0), Vec2::new(card_w - pad * 2.0 + 8.0, 26.0));
    let name = shot.path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let shown = widgets::fit(ui, &name, text::title(), title_rect.width() - 8.0);
    let g = p.layout_no_wrap(shown, text::title(), color::TEXT);
    let tp = Pos2::new(title_rect.left() + 4.0, title_rect.center().y - g.size().y / 2.0);
    p.galley(tp, g, color::TEXT);
    let now_unix = rewarp::win_ffi::unix_now_secs();
    let meta_y = thumb.bottom() + 47.0;
    let meta = format!("{}  \u{b7}  {}", tr_ui(&ago(shot.at_unix, now_unix)), crate::ui::format_file_size(shot.bytes));
    let meta = widgets::fit(ui, &meta, text::body(), card.right() - card.left() - pad * 2.0);
    p.text(Pos2::new(card.left() + pad, meta_y), Align2::LEFT_CENTER, meta, text::body(), color::TEXT_DIM);
    if dim > 0 {
        let info = Rect::from_min_max(Pos2::new(card.left(), thumb.bottom()), card.max);
        p.rect_filled(info, Rounding { nw: 0.0, ne: 0.0, sw: radius::MD, se: radius::MD }, Color32::from_black_alpha(dim));
    }
    // Selected: a lime outline. Hover: a thin, soft edge (no wash).
    if selected {
        p.rect_stroke(card.shrink(1.0), Rounding::same(radius::MD), Stroke::new(2.0_f32, color::ACCENT_DEFAULT));
    } else if hover_t > 0.0 && !selection_mode {
        p.rect_stroke(card.shrink(0.5), Rounding::same(radius::MD), Stroke::new(1.0_f32, widgets::lerp(color::SURFACE, color::CARD_EDGE_HOVER, hover_t)));
    }

    if tick_resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
        return Some(Act::Select { idx: pos, toggle: true, shift });
    }
    if chip_resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
        return Some(Act::Trash(shot.path.clone()));
    }
    if resp.secondary_clicked() {
        if let Some(at) = ui.ctx().pointer_interact_pos() {
            return Some(Act::Menu(shot.path.clone(), at));
        }
    }
    if resp.clicked() {
        if ctrl || shift || selection_mode {
            return Some(Act::Select { idx: pos, toggle: ctrl || !shift, shift });
        }
        return Some(Act::Open(shot.path.clone()));
    }
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    None
}

/// Ctrl/tick toggles one picture; Shift selects a range from the last anchor.
fn select_click(page: &mut Page, order: &[usize], pos: usize, toggle: bool, shift: bool) {
    let at = |i: usize| order.get(i).and_then(|&f| page.files.get(f)).map(|s| s.path.clone());
    if shift {
        let anchor = page.anchor.unwrap_or(pos).min(order.len().saturating_sub(1));
        let (a, b) = if anchor <= pos { (anchor, pos) } else { (pos, anchor) };
        for i in a..=b {
            if let Some(p) = at(i) {
                if !page.selected.contains(&p) {
                    page.selected.push(p);
                }
            }
        }
        page.anchor = Some(pos);
    } else if toggle {
        if let Some(p) = at(pos) {
            if let Some(q) = page.selected.iter().position(|x| *x == p) {
                page.selected.remove(q);
            } else {
                page.selected.push(p);
            }
            page.anchor = Some(pos);
        }
    }
}

/// The right-click menus: a picture and the empty page space.
fn render_menus(ctx: &egui::Context, state: &mut RewarpUiState, now: f64) {
    if let Some(pos) = state.clean.shots.panel_menu {
        let id = Id::new("clean_shots_panel_menu");
        let (mut refresh, mut open) = (false, false);
        let close = widgets::popup_menu(ctx, id, pos, 180.0, |ui| {
            if menu_item(ui, "Refresh", ItemKind::Normal, None) {
                refresh = true;
            }
            if menu_item(ui, "Open folder", ItemKind::Normal, None) {
                open = true;
            }
        });
        if refresh || open || close {
            if refresh {
                let clips = state.snapshot.config.clips_folder.clone();
                state.clean.shots.scan(ctx, &clips, true);
            }
            if open {
                let dir = Path::new(&state.snapshot.config.clips_folder).join("Screenshots");
                rewarp::win_ffi::reveal_in_explorer(&dir.to_string_lossy());
            }
            widgets::forget_menu(ctx, id);
            state.clean.shots.panel_menu = None;
        }
    }
    let Some((path, pos)) = state.clean.shots.menu.clone() else {
        return;
    };
    let page = &mut state.clean.shots;
    let targets: Vec<PathBuf> = if page.selected.len() > 1 && page.selected.contains(&path) {
        page.selected.clone()
    } else {
        vec![path.clone()]
    };
    let many = targets.len() > 1;
    enum Act {
        Open,
        Show,
        Copy,
        Delete,
    }
    let mut act = None;
    let id = Id::new("clean_shots_menu");
    let close = widgets::popup_menu(ctx, id, pos, 230.0, |ui| {
        if many {
            menu_heading(ui, &format!("{} {}", targets.len(), tr_ui("screenshots selected")));
            menu_divider(ui);
            if menu_item(ui, "Copy to clipboard", ItemKind::Normal, None) {
                act = Some(Act::Copy);
            }
            if menu_item(ui, "Show in File Explorer", ItemKind::Normal, None) {
                act = Some(Act::Show);
            }
            menu_divider(ui);
            if menu_item(ui, "Delete screenshots", ItemKind::Danger, None) {
                act = Some(Act::Delete);
            }
        } else {
            if menu_item(ui, "Open", ItemKind::Primary, None) {
                act = Some(Act::Open);
            }
            if menu_item(ui, "Show in File Explorer", ItemKind::Normal, None) {
                act = Some(Act::Show);
            }
            menu_divider(ui);
            if menu_item(ui, "Copy to clipboard", ItemKind::Normal, None) {
                act = Some(Act::Copy);
            }
            menu_divider(ui);
            // Delete goes to the Recycle Bin, where it can be restored.
            if menu_item(ui, "Delete", ItemKind::Danger, None) {
                act = Some(Act::Delete);
            }
        }
    });
    match act {
        Some(Act::Open) => {
            for t in &targets {
                rewarp::win_ffi::open_file(&t.to_string_lossy());
            }
        }
        Some(Act::Show) => {
            rewarp::win_ffi::reveal_in_explorer(&targets[0].to_string_lossy());
        }
        Some(Act::Copy) => {
            let ok = rewarp::win_ffi::copy_file_to_clipboard(&targets[0].to_string_lossy());
            let msg = if ok { "Screenshot copied. Paste it anywhere with Ctrl+V" } else { "Couldn't copy the screenshot" };
            state.status_banner = Some((tr_ui(msg).to_owned(), now));
        }
        Some(Act::Delete) => delete(&targets, page),
        None => {}
    }
    if act.is_some() || close {
        page.menu = None;
        widgets::forget_menu(ctx, id);
    }
}

/// The bar that slides up from the bottom while pictures are selected, like
/// the library's.
fn selection_bar(ctx: &egui::Context, state: &mut RewarpUiState, now: f64, blocked: bool) {
    let active = !state.clean.shots.selected.is_empty() && !blocked;
    let t = ctx.animate_bool_with_time(Id::new("clean_shots_bar"), active, 0.16);
    if t <= 0.001 {
        ctx.data_mut(|d| d.insert_temp(Id::new("clean_shots_bar_rect"), Rect::NOTHING));
        return;
    }
    let ease = 1.0 - (1.0 - t) * (1.0 - t);
    let count = state.clean.shots.selected.len();

    let screen = ctx.screen_rect();
    let w = 600.0_f32.min(screen.width() - 32.0);
    let y = screen.bottom() - 24.0 - selection::BAR_H + (1.0 - ease) * 24.0;
    let rect = Rect::from_min_size(Pos2::new(screen.center().x - w / 2.0, y), Vec2::new(w, selection::BAR_H));
    ctx.data_mut(|d| d.insert_temp(Id::new("clean_shots_bar_rect"), rect));

    egui::Area::new(Id::new("clean_shots_bar_area"))
        .order(egui::Order::Foreground)
        .fixed_pos(rect.min)
        .show(ctx, |ui| {
            ui.set_opacity(ease);
            let p = ui.painter();
            p.add(
                egui::epaint::Shadow {
                    offset: Vec2::new(0.0, 10.0),
                    blur: 30.0,
                    spread: 0.0,
                    color: Color32::from_black_alpha(150),
                }
                .as_shape(rect, Rounding::same(radius::MD)),
            );
            p.rect_filled(rect, Rounding::same(radius::MD), color::POPOVER);
            p.rect_stroke(rect, Rounding::same(radius::MD), Stroke::new(1.0_f32, color::LINE));

            let mut row = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(rect.shrink2(Vec2::new(space::MD, 0.0)))
                    .layout(egui::Layout::left_to_right(egui::Align::Center)),
            );
            row.spacing_mut().item_spacing.x = space::XS;

            // Count badge + label, both centred on the bar's middle line.
            let lbl = tr_ui(if count == 1 { "screenshot selected" } else { "screenshots selected" });
            let g = row.painter().layout_no_wrap(lbl.to_owned(), text::label(), color::TEXT);
            let (lr, _) = row.allocate_exact_size(Vec2::new(24.0 + space::SM + g.size().x, 36.0), Sense::hover());
            let badge = Pos2::new(lr.left() + 12.0, lr.center().y);
            row.painter().circle_filled(badge, 12.0, color::ACCENT_DEFAULT);
            row.painter().text(badge, Align2::CENTER_CENTER, count.to_string(), text::label(), color::ON_PRIMARY);
            row.painter().galley(Pos2::new(lr.left() + 24.0 + space::SM, lr.center().y - g.size().y / 2.0), g, color::TEXT);
            row.add_space(space::MD);

            let paths: Vec<PathBuf> = state.clean.shots.selected.clone();
            if selection::bar_button(&mut row, icons::COPY, "Copy to clipboard", false).clicked() {
                let ok = rewarp::win_ffi::copy_file_to_clipboard(&paths[0].to_string_lossy());
                let msg = if ok { "Screenshot copied. Paste it anywhere with Ctrl+V" } else { "Couldn't copy the screenshot" };
                state.status_banner = Some((tr_ui(msg).to_owned(), now));
            }
            if selection::bar_button(&mut row, icons::FOLDER_OPEN, "Show in File Explorer", false).clicked() {
                rewarp::win_ffi::reveal_in_explorer(&paths[0].to_string_lossy());
            }
            if selection::bar_button(&mut row, icons::TRASH, "Delete", true)
                .on_hover_text(tr_ui("Goes to the Recycle Bin. Shortcut: Delete"))
                .clicked()
            {
                delete(&paths, &mut state.clean.shots);
            }
            row.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if close_button(ui, 32.0).on_hover_text(tr_ui("Clear selection (Esc)")).clicked() {
                    state.clean.shots.clear();
                }
            });
        });
}

/// Sends the pictures to the Recycle Bin and forgets them.
fn delete(paths: &[PathBuf], page: &mut Page) {
    for p in paths {
        let _ = rewarp::win_ffi::move_to_recycle_bin(p);
    }
    page.files.retain(|s| !paths.contains(&s.path));
    page.selected.retain(|s| !paths.contains(s));
    page.anchor = None;
}

/// How long ago a moment was, in the library's words.
fn ago(at_unix: i64, now_unix: i64) -> String {
    let delta = (now_unix - at_unix).max(0);
    if delta < 60 {
        "Just now".to_owned()
    } else if delta < 3600 {
        format!("{}m ago", delta / 60)
    } else if delta < 86_400 {
        format!("{}h ago", delta / 3600)
    } else {
        format!("{}d ago", delta / 86_400)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The scan lists the folder's pictures and `take` turns them into
    /// textures, newest first.
    #[test]
    fn the_page_lists_and_takes_pictures() {
        let temp = std::env::temp_dir().join(format!("zec_shots_test_{}", std::process::id()));
        let dir = temp.join("Screenshots");
        let _ = std::fs::remove_dir_all(&temp);
        std::fs::create_dir_all(&dir).unwrap();
        let make = |x: u8| image::RgbaImage::from_fn(32, 18, |_, _| image::Rgba([x, x, 120, 255]));
        make(10).save(dir.join("older.png")).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(120));
        make(20).save(dir.join("newest.png")).unwrap();
        // Not a picture: ignored.
        std::fs::write(dir.join("notes.txt"), b"hello").unwrap();

        let ctx = egui::Context::default();
        let mut page = Page::default();
        page.scan(&ctx, &temp.to_string_lossy(), false);
        for _ in 0..100 {
            page.take(&ctx);
            if page.files.len() == 2 && !page.scanning {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert_eq!(page.files.len(), 2, "the pictures");
        assert!(!page.scanning, "the scan ended");
        assert!(page.files[0].path.ends_with("newest.png"), "newest first");
        assert!(page.files[0].pic.size_vec2().x > 0.0);
        assert!(page.files.iter().any(|s| s.bytes > 0), "the size came along");
        // The orders: newest as scanned, oldest turned around, name sorted.
        page.rebuild_order();
        assert_eq!(page.order, vec![0, 1]);
        page.sort = ShotSort::Oldest;
        page.rebuild_order();
        assert_eq!(page.order, vec![1, 0]);
        page.sort = ShotSort::Name;
        page.rebuild_order();
        assert_eq!(page.order, vec![0, 1], "newest.png sorts before older.png");
        let _ = std::fs::remove_dir_all(&temp);
    }
}