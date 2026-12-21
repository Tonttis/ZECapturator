//! Screenshots page: the pictures saved during play, newest first. The list
//! and its small pictures are made on a background thread; only the rows in
//! view are laid out.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};

use egui::{Align, Color32, Layout, Pos2, Rect, RichText, Rounding, Sense, TextureHandle, TextureOptions, Ui, Vec2};
use rewarp::ui_kit::icons;
use rewarp::ui_kit::theme::{color, radius, space, text};
use rewarp::ui_kit::{Button, ConfirmDialog, DialogOutcome};

use crate::state::RewarpUiState;
use crate::ui::tr_ui;

use super::{stills, widgets};

/// Width of a tile's picture before it is fitted to the window; 16:9.
const TILE_W: f32 = 216.0;
/// Room under a picture for its name.
const NAME_H: f32 = 20.0;
/// Between tiles.
const GAP: f32 = space::MD;
/// Most pictures the page keeps.
const MOST: usize = 500;
/// Size of the small trash chip on a hovered tile.
const CHIP: f32 = 24.0;

pub struct Page {
    /// The clips folder the list belongs to.
    folder: String,
    /// A scan runs in the background.
    scanning: bool,
    rx: Option<Receiver<(PathBuf, egui::ColorImage)>>,
    files: Vec<Shot>,
    /// One picture waiting for its delete question.
    confirm: Option<PathBuf>,
}

struct Shot {
    path: PathBuf,
    pic: TextureHandle,
}

impl Default for Page {
    fn default() -> Self {
        Self { folder: String::new(), scanning: false, rx: None, files: Vec::new(), confirm: None }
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
        self.scanning = true;
        let (tx, rx) = mpsc::channel();
        let dir = Path::new(clips).join("Screenshots");
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let mut files: Vec<(Option<std::time::SystemTime>, PathBuf)> = std::fs::read_dir(&dir)
                .into_iter()
                .flatten()
                .flatten()
                .map(|f| (f.metadata().and_then(|m| m.modified()).ok(), f.path()))
                .filter(|f| rewarp::editor::media::is_picture(&f.1))
                .collect();
            files.sort_by(|a, b| b.cmp(a));
            for (_, path) in files.into_iter().take(MOST) {
                let Some(img) = image::open(&path).ok().map(|i| i.thumbnail(420, 420).to_rgba8()) else { continue };
                let img = egui::ColorImage::from_rgba_unmultiplied([img.width() as usize, img.height() as usize], img.as_raw());
                // The window was closed.
                if tx.send((path, img)).is_err() {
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
                Ok((path, img)) => {
                    let pic = ctx.load_texture("screenshot", img, TextureOptions::LINEAR);
                    self.files.push(Shot { path, pic });
                }
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => done = true,
            }
        }
        self.rx = None;
        self.scanning = false;
    }
}

pub(super) fn render(ui: &mut Ui, state: &mut RewarpUiState, _now: f64) {
    let page = &mut state.clean.shots;
    let clips = state.snapshot.config.clips_folder.clone();
    let ctx = ui.ctx().clone();
    page.scan(&ctx, &clips, false);
    page.take(&ctx);

    widgets::above_scroll(ui, |ui| header(ui, page, &ctx, &clips));

    widgets::page_scroll(ui, "clean_screenshots_scroll", |ui| {
        if page.files.is_empty() {
            if !page.scanning {
                empty(ui);
            }
        } else {
            grid(ui, page);
        }
        ui.add_space(space::XXL);
    });

    confirm_delete(ui, page);
}

fn header(ui: &mut Ui, page: &mut Page, ctx: &egui::Context, clips: &str) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(tr_ui("Screenshots")).font(text::heading()).color(color::TEXT));
        if !page.files.is_empty() {
            ui.label(RichText::new(page.files.len().to_string()).font(text::body()).color(color::TEXT_MUTED));
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui.add(Button::secondary(tr_ui("Refresh")).icon(icons::RESTORE)).clicked() {
                page.scan(ctx, clips, true);
            }
            let dir = Path::new(clips).join("Screenshots");
            if ui.add(Button::secondary(tr_ui("Open folder")).icon(icons::FOLDER_OPEN)).clicked() {
                rewarp::win_ffi::reveal_in_explorer(&dir.to_string_lossy());
            }
        });
    });
    ui.add_space(space::LG);
}

fn empty(ui: &mut Ui) {
    ui.add_space(space::XXL);
    ui.vertical_centered(|ui| {
        icons::paint(ui.painter(), ui.cursor().center_top() + Vec2::new(0.0, 20.0), icons::CAMERA, 36.0, color::TEXT_DIM);
        ui.add_space(space::XL);
        ui.label(RichText::new(tr_ui("No screenshots found")).font(text::title()).color(color::TEXT));
    });
}

/// What a tile asked for.
enum Action {
    Open(usize),
    Delete(usize),
}

/// Grid of pictures, virtualised: only visible rows are laid out.
fn grid(ui: &mut Ui, page: &mut Page) {
    let avail = ui.available_width();
    let cols = ((avail + GAP) / (TILE_W + GAP)).floor().max(1.0) as usize;
    let tile_w = (avail - GAP * (cols - 1) as f32) / cols as f32;
    let tile_h = (tile_w * 9.0 / 16.0).round();
    let row_h = tile_h + NAME_H + GAP;
    let rows = page.files.len().div_ceil(cols);

    let start_y = ui.cursor().top();
    let clip_r = ui.clip_rect();
    let first = (((clip_r.top() - start_y) / row_h).floor().max(0.0) as usize).min(rows);
    let last = (((clip_r.bottom() - start_y) / row_h).ceil().max(0.0) as usize).min(rows);

    let mut actions: Vec<Action> = Vec::new();
    ui.allocate_space(Vec2::new(avail, first as f32 * row_h));
    for row in first..last {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = GAP;
            for col in 0..cols {
                let at = row * cols + col;
                let Some(shot) = page.files.get(at) else { break };
                if let Some(action) = tile(ui, shot, at, tile_w, tile_h) {
                    actions.push(action);
                }
            }
        });
        ui.add_space(GAP);
    }
    ui.allocate_space(Vec2::new(avail, rows.saturating_sub(last) as f32 * row_h));

    for action in actions {
        match action {
            Action::Open(at) => {
                if let Some(shot) = page.files.get(at) {
                    rewarp::win_ffi::open_file(&shot.path.to_string_lossy());
                }
            }
            Action::Delete(at) => {
                if let Some(shot) = page.files.get(at) {
                    page.confirm = Some(shot.path.clone());
                }
            }
        }
    }
}

/// One picture with its name. Click opens it; hovering shows a trash chip.
fn tile(ui: &mut Ui, shot: &Shot, at: usize, w: f32, h: f32) -> Option<Action> {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, h + NAME_H), Sense::click());
    let pic = Rect::from_min_size(rect.min, Vec2::new(w, h));
    let hovered = resp.hovered();
    ui.painter().rect_filled(pic, Rounding::same(radius::SM), if hovered { color::HOVER } else { color::INSET });
    crate::art::paint_rounded_image(
        ui.painter(),
        shot.pic.id(),
        pic,
        Rounding::same(radius::SM),
        stills::fill_uv(shot.pic.size_vec2(), pic),
        Color32::WHITE,
    );
    let name = shot.path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let label = Rect::from_min_size(Pos2::new(rect.left(), rect.top() + h), Vec2::new(w, NAME_H));
    ui.put(label, egui::Label::new(RichText::new(name).font(text::label()).color(color::TEXT_MUTED)).truncate());

    if hovered {
        let chip = Rect::from_min_size(pic.right_top() - Vec2::new(CHIP + 4.0, 4.0), Vec2::splat(CHIP));
        ui.painter().rect_filled(chip, Rounding::same(radius::SM), color::SURFACE);
        icons::paint(ui.painter(), chip.center(), icons::TRASH, CHIP * 0.6, color::TEXT);
        let tres = ui.allocate_rect(chip, Sense::click());
        if tres.clicked() {
            return Some(Action::Delete(at));
        }
    }
    if resp.clicked() {
        return Some(Action::Open(at));
    }
    None
}

fn confirm_delete(ui: &mut Ui, page: &mut Page) {
    let Some(path) = page.confirm.clone() else { return };
    let ask = ConfirmDialog::new("delete_screenshot", tr_ui("Delete this screenshot?"), tr_ui("It goes to the Recycle Bin."))
        .confirm(tr_ui("Delete"))
        .cancel(tr_ui("Cancel"))
        .destructive()
        .show(ui.ctx());
    if ask == DialogOutcome::Confirmed {
        let _ = rewarp::win_ffi::move_to_recycle_bin(&path);
        page.files.retain(|s| s.path != path);
        page.confirm = None;
    } else if ask != DialogOutcome::Open {
        page.confirm = None;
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
        let _ = std::fs::remove_dir_all(&temp);
    }
}
