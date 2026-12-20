//! Bottom row of the clip viewer. Nothing changed: Copy, Edit, Compress and
//! Delete. With edits: Reset, Replace original and Save as new clip join them.

use super::*;
use rewind::ui_kit::theme::{color, space, text};
use rewind::ui_kit::{icons, Button};

pub(super) const ROW_H: f32 = 34.0;

/// How much the row has to shorten so that all buttons fit. Worked out for
/// the full set of buttons, so nothing changes size when edits appear.
struct Fit {
    /// Only icons for Compress, then for Copy and Reset too.
    short_compress: bool,
    icons: bool,
}

impl Fit {
    fn of(ui: &Ui, width: f32) -> Self {
        let w = |s: &str| ui.painter().layout_no_wrap(s.to_owned(), text::label(), color::TEXT).size().x;
        let pad = space::LG * 2.0;
        let icon = 16.0 + space::SM;
        let fixed = w(tr_ui("Save as new clip")) + w(tr_ui("Replace original")) + pad * 2.0 + space::SM * 6.0 + space::LG;
        let named = w(tr_ui("Copy")) + w(tr_ui("Edit")) + w(tr_ui("Reset")) + w(tr_ui("Delete")) + pad * 4.0 + space::SM * 2.0 + icon * 3.0;
        // Sized for "Compressing 100%", the longest it gets.
        let compress = w(&format!("{} 100%", tr_ui("Compressing"))) + pad + icon;
        Self {
            short_compress: fixed + named + compress > width,
            icons: fixed + named + pad + 16.0 > width,
        }
    }
}

/// A deleted clip can be put back or deleted for good.
pub(super) fn render_trash_row(ui: &mut Ui, state: &mut RewindUiState, f: &ViewerFrame, rect: Rect) {
    let mut row = ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(Layout::left_to_right(Align::Center)));
    row.spacing_mut().item_spacing.x = space::SM;
    if row.add(Button::accent(tr_ui("Restore")).icon(icons::RESTORE)).clicked() {
        crate::ui::clean::trash::restore(f.ctx, state, f.clip.id, f.now_secs);
    }
    // At the other end, so that it is not hit by accident.
    let mut right = ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(Layout::right_to_left(Align::Center)));
    if right.add(Button::danger(tr_ui("Delete forever")).icon(icons::TRASH)).clicked() {
        state.clean.forever = Some(crate::ui::clean::trash::Forever::Clip(f.clip.id));
    }
}

/// Returns true when the clip should be deleted.
pub(super) fn render_action_row(ui: &mut Ui, state: &mut RewindUiState, f: &ViewerFrame, l: &ModalLayout, rect: Rect) -> bool {
    let ViewerFrame { clip, has_unsaved_edits, .. } = *f;
    let mut left = ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(Layout::left_to_right(Align::Center)));
    left.spacing_mut().item_spacing.x = space::SM;
    let fit = Fit::of(ui, rect.width());
    let copy_ok = state.copy_rx.is_none();
    let copy_tip = tr_ui("Copy the video, ready to paste");
    let copy = Button::secondary(if fit.icons { "" } else { tr_ui("Copy") }).icon(icons::COPY).enabled(copy_ok);
    if left.add(copy).on_hover_text(copy_tip).clicked() && copy_ok {
        copy_video_to_clipboard(state, f, l);
    }
    let edit = Button::secondary(if fit.icons { "" } else { tr_ui("Edit") }).icon(icons::TRIM);
    if left.add(edit).on_hover_text(tr_ui("Cut, add text and music")).clicked() {
        crate::ui::editor::open(f.ctx, state, clip);
        return false;
    }
    compress::button(&mut left, state, f, fit.short_compress);
    let delete = Button::danger(if fit.short_compress { "" } else { tr_ui("Delete") }).icon(icons::TRASH);
    let mut right = ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(Layout::right_to_left(Align::Center)));
    right.spacing_mut().item_spacing.x = space::SM;
    let delete = right.add(delete).on_hover_text(format!("{} (Del)", tr_ui("Delete"))).clicked();

    let vis = ui.ctx().animate_bool_with_time(Id::new(("save_trim_vis", clip.id)), has_unsaved_edits, 0.14);
    if vis < 0.02 {
        return delete;
    }
    right.add_space(space::LG);
    right.multiply_opacity(vis);
    let save = |ui: &mut Ui, b: Button<'_>| {
        ui.add(b.enabled(vis > 0.5)).clicked() && vis > 0.5
    };
    if save(&mut right, Button::accent(tr_ui("Save as new clip"))) {
        save_edits(state, f, l, false);
    }
    if save(&mut right, Button::secondary(tr_ui("Replace original"))) {
        state.trim_replace_confirm = Some(clip.id);
    }
    let reset = Button::ghost(if fit.icons { "" } else { tr_ui("Reset") });
    let reset = if fit.icons { reset.icon(icons::RESTORE) } else { reset };
    if right.add(reset).on_hover_text(tr_ui("Undo all changes")).clicked() {
        reset_edits(state, f, l);
    }
    delete
}

/// Sends the trim and audio choices to the daemon and closes the
/// viewer. `overwrite` replaces the clip; otherwise a new one is made.
pub(super) fn save_edits(state: &mut RewindUiState, f: &ViewerFrame, l: &ModalLayout, overwrite: bool) {
    let n = l.audio_tracks().len();
    if overwrite {
        // Let go of the file first: it is about to be replaced.
        drop(state.player.decoder.take());
        state.film.clear();
        state.scrub.clear();
        state.player.texture = None;
        state.invalidate_thumb_cache(&f.clip.thumb_path);
    }
    let req = IpcRequest::TrimClip(rewind::ipc::TrimEdit {
        id: f.clip.id,
        start_secs: state.trim_start_secs,
        end_secs: state.trim_end_secs,
        overwrite,
        muted_audio_tracks: state.effective_muted_tracks(n),
        cut_ranges: Vec::new(),
        audio_mute_ranges: Vec::new(),
        track_volumes: state.active_stem_gains_vec(n),
    });
    state.dispatch_ipc(req, f.now_secs);
    state.close_clip_modal();
}

/// Puts the clip back to how it was opened.
fn reset_edits(state: &mut RewindUiState, f: &ViewerFrame, l: &ModalLayout) {
    state.trim_start_secs = 0.0;
    state.trim_end_secs = f.dur;
    state.edit_muted_tracks.clear();
    push_edit_state(state, l.audio_tracks().len());
}

/// Copies the video to the clipboard as it looks right now. With a trim or
/// other edits, an edited copy is made on a background thread first.
fn copy_video_to_clipboard(state: &mut RewindUiState, f: &ViewerFrame, l: &ModalLayout) {
    let ViewerFrame { clip, now_secs, .. } = *f;
    let audio_tracks = l.audio_tracks();
    let track_cnt = audio_tracks.len();
    if f.has_unsaved_edits {
        let clip_id = clip.id;
        let clip_fp = clip.file_path.clone();
        let t_start = state.trim_start_secs;
        let t_end = state.trim_end_secs;
        let mt = state.effective_muted_tracks(track_cnt);
        let tv = state.active_stem_gains_vec(track_cnt);
        state.status_banner = Some((
            "Copying your edited clip...".to_owned(),
            now_secs,
        ));
        let (tx, rx) = std::sync::mpsc::channel();
        state.copy_rx = Some(rx);
        let repaint = f.ctx.clone();
        std::thread::spawn(move || {
            let temp_dir = std::env::temp_dir();
            let mut prior: Vec<(std::time::SystemTime, std::path::PathBuf)> =
                std::fs::read_dir(&temp_dir)
                    .ok()
                    .into_iter()
                    .flatten()
                    .flatten()
                    .filter_map(|e| {
                        let name = e.file_name();
                        let ns = name.to_string_lossy();
                        if ns.starts_with("rewind_copy_") && ns.ends_with(".mp4") {
                            let m = e
                                .metadata()
                                .and_then(|md| md.modified())
                                .unwrap_or(std::time::UNIX_EPOCH);
                            Some((m, e.path()))
                        } else {
                            None
                        }
                    })
                    .collect();
            prior.sort_by_key(|(t, _)| *t);
            if prior.len() > 1 {
                for (_, old_p) in &prior[..prior.len() - 1] {
                    let _ = std::fs::remove_file(old_p);
                }
            }
            let unix_secs = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            let tmp = temp_dir.join(format!(
                "rewind_copy_{clip_id}_{unix_secs}.mp4"
            ));
            let spec = rewind::remuxer::ClipEditSpec {
                start_secs: t_start,
                end_secs: t_end,
                cut_ranges: &[],
                muted_audio_tracks: &mt,
                audio_mute_ranges: &[],
                track_volumes: &tv,
                cancel: None,
            };
            // Never falls back to the unedited clip: it may hold parts the
            // user cut out on purpose.
            let res = rewind::remuxer::edit_mp4_lossless(std::path::Path::new(&clip_fp), &tmp, &spec).and_then(|_| {
                if copy_file_to_clipboard(&tmp.to_string_lossy()) {
                    Ok(())
                } else {
                    Err("the clipboard is in use".to_owned())
                }
            });
            let _ = tx.send(res);
            repaint.request_repaint();
        });
    } else if copy_file_to_clipboard(&clip.file_path) {
        state.status_banner = Some((
            "Copied video file to clipboard".to_owned(),
            now_secs,
        ));
    } else {
        state.status_banner = Some((
            "Failed to copy video to clipboard".to_owned(),
            now_secs,
        ));
    }
}
