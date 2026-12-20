//! Importing clips from other clippers: the dialog opened from
//! Settings → Storage → "Import from another clipper".
//!
//! The daemon scans known clipper folders (`ScanExternalClips`); the user
//! ticks sources, optionally adds a folder by hand, then the daemon copies or
//! moves the files (`ImportExternalClips`). Nothing here touches the disk on
//! the UI thread: "Add folder…" picks and inspects on a background thread.

use std::sync::{Arc, Mutex};

use super::*;
use egui::Align2;
use rewind::library::ExternalClipSource;
use rewind::ui_kit::theme::{color, radius, space, text};
use rewind::ui_kit::{modal, Button, Toggle};

const ROW_H: f32 = 56.0;
const PREVIEW_ROWS: usize = 25;

/// Result of "Add folder…": `None` while the picker is open, then
/// `Some(None)` (cancelled), `Some(Some(Ok(src)))` or `Some(Some(Err(())))`
/// (no clips in that folder).
type PickSlot = Arc<Mutex<Option<Option<Result<ExternalClipSource, ()>>>>>;

fn format_bytes_human(bytes: u64) -> String {
    if bytes >= 1024 * 1024 * 1024 {
        format!("{:.1} GB", bytes as f64 / (1024.0 * 1024.0 * 1024.0))
    } else {
        format!("{:.0} MB", (bytes as f64 / (1024.0 * 1024.0)).max(1.0))
    }
}

pub(in crate::ui) fn render_import_modal(ctx: &egui::Context, state: &mut RewindUiState, now_secs: f64) {
    if !state.show_import_modal {
        return;
    }
    let pick_id = Id::new("import_pick_folder");
    take_picked_folder(ctx, state, pick_id, now_secs);
    let picking = ctx.data(|d| d.get_temp::<PickSlot>(pick_id)).is_some();

    let mut import = false;
    let mut add_folder = false;
    let mut cancel = false;
    let ((), dismissed) = modal(ctx, Id::new("rewind_import_modal"), 580.0, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        ui.label(RichText::new(tr_ui("Import clips")).font(text::heading()).color(color::TEXT));
        ui.add_space(space::XS + 2.0);
        ui.label(
            RichText::new(tr_ui("Pick the folders to bring into your library."))
                .font(text::body())
                .color(color::TEXT_MUTED),
        );
        ui.add_space(space::LG);

        if !state.external_scan_done {
            empty_box(ui, tr_ui("Looking for clips…"), "");
        } else if state.external_sources.is_empty() {
            empty_box(
                ui,
                tr_ui("No clips from other apps found"),
                tr_ui("Checked Medal, ShadowPlay, OBS, SteelSeries, Outplayed and Game Bar."),
            );
        } else {
            egui::ScrollArea::vertical().max_height(280.0).auto_shrink([false, true]).show(ui, |ui| {
                for i in 0..state.external_sources.len() {
                    source_row(ui, state, i);
                    ui.add_space(space::SM - 2.0);
                }
            });
        }

        ui.add_space(space::LG);
        let sel_clips: usize = state
            .external_sources
            .iter()
            .zip(&state.external_selected)
            .filter(|(_, on)| **on)
            .map(|(s, _)| s.clip_count)
            .sum();
        ui.horizontal(|ui| {
            ui.add(Toggle::new(&mut state.external_move_files, color::ACCENT_DEFAULT));
            ui.add_space(space::XS);
            ui.label(RichText::new(tr_ui("Move instead of copy")).font(text::body()).color(color::TEXT_MUTED));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let label = if sel_clips > 0 { format!("{} ({sel_clips})", tr_ui("Import")) } else { tr_ui("Import").to_owned() };
                import = ui.add_enabled(sel_clips > 0, Button::primary(&label)).clicked();
                let add_label = if picking { tr_ui("Adding…") } else { tr_ui("Add folder…") };
                add_folder = ui.add_enabled(!picking, Button::secondary(add_label)).clicked();
                cancel = ui.add(Button::ghost(tr_ui("Cancel"))).clicked();
            });
        });
    });

    if add_folder {
        let slot: PickSlot = Arc::default();
        ctx.data_mut(|d| d.insert_temp(pick_id, slot.clone()));
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let res = rewind::win_ffi::pick_folder_dialog("").map(|folder| {
                rewind::library::inspect_clip_folder("Custom Folder", std::path::Path::new(&folder)).ok_or(())
            });
            if let Ok(mut g) = slot.lock() {
                *g = Some(res);
            }
            ctx.request_repaint();
        });
    }
    if import {
        let folders: Vec<String> = state
            .external_sources
            .iter()
            .zip(&state.external_selected)
            .filter(|(_, on)| **on)
            .map(|(s, _)| s.folder.to_string_lossy().into_owned())
            .collect();
        state.send_async(IpcRequest::ImportExternalClips { folders, move_files: state.external_move_files });
        state.show_import_modal = false;
    }
    if cancel || dismissed {
        state.show_import_modal = false;
    }
}

/// Picks up the "Add folder…" result once the background thread is done.
fn take_picked_folder(ctx: &egui::Context, state: &mut RewindUiState, pick_id: Id, now_secs: f64) {
    let Some(slot) = ctx.data(|d| d.get_temp::<PickSlot>(pick_id)) else { return };
    let Some(done) = slot.lock().ok().and_then(|mut g| g.take()) else { return };
    ctx.data_mut(|d| d.remove::<PickSlot>(pick_id));
    match done {
        Some(Ok(src)) => {
            if !state.external_sources.iter().any(|s| s.folder == src.folder) {
                state.external_sources.push(src);
                state.external_selected.push(true);
            }
        }
        Some(Err(())) => {
            state.status_banner = Some((tr_ui("No .mp4 or .mkv clips found in that folder").to_owned(), now_secs));
        }
        None => {}
    }
}

fn empty_box(ui: &mut Ui, title: &str, sub: &str) {
    let (r, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 92.0), Sense::hover());
    let p = ui.painter();
    p.rect_filled(r, Rounding::same(radius::MD), color::INSET);
    let dy = if sub.is_empty() { 0.0 } else { 10.0 };
    p.text(Pos2::new(r.center().x, r.center().y - dy), Align2::CENTER_CENTER, title, text::label(), color::TEXT);
    if !sub.is_empty() {
        p.text(Pos2::new(r.center().x, r.center().y + 11.0), Align2::CENTER_CENTER, sub, text::caption(), color::TEXT_MUTED);
    }
}

/// One detected source: tick box, name, folder, clip count and a
/// Preview / Hide toggle that lists the clips it would import.
fn source_row(ui: &mut Ui, state: &mut RewindUiState, i: usize) {
    let checked = state.external_selected.get(i).copied().unwrap_or(true);
    let preview_open = state.external_preview_idx == Some(i);
    let (row, row_resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), ROW_H), Sense::click());
    let prev_rect = Rect::from_center_size(Pos2::new(row.right() - 44.0, row.center().y), Vec2::new(72.0, 28.0));
    let prev_clicked = ui.put(prev_rect, Button::ghost(tr_ui(if preview_open { "Hide" } else { "Preview" })).small()).clicked();
    let hovered = row_resp.hovered() && !ui.rect_contains_pointer(prev_rect);

    let src = &state.external_sources[i];
    let p = ui.painter();
    let fill = if hovered { color::HOVER } else if checked { color::RAISED } else { color::SURFACE };
    p.rect_filled(row, Rounding::same(radius::MD), fill);

    rewind::ui_kit::paint_tick(p, Pos2::new(row.left() + 22.0, row.center().y), checked);

    let text_x = row.left() + 44.0;
    let count = format!("{} {} · {}", src.clip_count, tr_ui(if src.clip_count == 1 { "clip" } else { "clips" }), format_bytes_human(src.total_bytes));
    let count_w = p.layout_no_wrap(count.clone(), text::caption(), color::TEXT_MUTED).size().x;
    let count_right = prev_rect.left() - space::MD;
    p.text(Pos2::new(count_right, row.center().y), Align2::RIGHT_CENTER, count, text::caption(), color::TEXT_MUTED);
    let max_w = (count_right - count_w - space::MD - text_x).max(40.0);
    p.text(Pos2::new(text_x, row.top() + 19.0), Align2::LEFT_CENTER, fit_text_width(p, &src.app_name, text::label(), max_w), text::label(), color::TEXT);
    let folder = fit_text_width(p, &src.folder.to_string_lossy(), text::caption(), max_w);
    p.text(Pos2::new(text_x, row.top() + 38.0), Align2::LEFT_CENTER, folder, text::caption(), color::TEXT_DIM);

    if prev_clicked {
        state.external_preview_idx = if preview_open { None } else { Some(i) };
    } else if row_resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
        if let Some(slot) = state.external_selected.get_mut(i) {
            *slot = !checked;
        }
    }

    if preview_open {
        let src = &state.external_sources[i];
        ui.add_space(space::XS);
        egui::Frame::none()
            .fill(color::INSET)
            .rounding(Rounding::same(radius::MD))
            .inner_margin(Margin::symmetric(space::MD, space::SM))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 2.0;
                for clip in src.clips.iter().take(PREVIEW_ROWS) {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(&clip.file_name).font(text::caption()).color(color::TEXT));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.label(RichText::new(format_bytes_human(clip.size_bytes)).font(text::caption()).color(color::TEXT_MUTED));
                            ui.add_space(space::SM);
                            ui.label(RichText::new(&clip.target_game).font(text::caption()).color(color::TEXT_MUTED));
                        });
                    });
                }
                if src.clips.len() > PREVIEW_ROWS {
                    ui.label(
                        RichText::new(format!("+ {} {}", src.clips.len() - PREVIEW_ROWS, tr_ui("more")))
                            .font(text::caption())
                            .color(color::TEXT_DIM),
                    );
                }
            });
    }
}
