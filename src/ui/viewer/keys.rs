//! Keyboard shortcuts of the clip viewer: Esc (close or leave fullscreen),
//! F (fullscreen), Left/Right (previous/next clip), Delete, Space and , / . (one frame back or on).

use super::*;

/// Handles the viewer's shortcuts. Returns true when the viewer must stop
/// drawing this frame (it was closed, or moved to another clip).
pub(super) fn handle_keys(state: &mut RewindUiState, f: &ViewerFrame) -> bool {
    let ViewerFrame { ctx, clip, now_secs, prev_clip_id, next_clip_id, has_unsaved_edits, modal_blocked, .. } = *f;
    let wants_kb = ctx.wants_keyboard_input();
    if ctx.input(|i| i.key_pressed(Key::Escape)) {
        // Innermost first: menu, rename, dialog, fullscreen, then the viewer.
        // Menus and the rename field react to Esc themselves.
        if std::mem::take(&mut state.compress_open) || menu_open(ctx, state) || state.rename_editing || wants_kb {
            return false;
        }
        if modal_blocked {
            state.edit_discard_prompt_open = false;
            state.trim_replace_confirm = None;
            state.clean.forever = None;
        } else if state.modal_fullscreen {
            state.modal_fullscreen = false;
        } else {
            return request_close(state, f);
        }
        return true;
    }
    if !wants_kb {
        if !modal_blocked && ctx.input(|i| i.key_pressed(Key::F)) {
            state.modal_fullscreen = !state.modal_fullscreen;
        }
        if !modal_blocked && ctx.input(|i| i.key_pressed(Key::ArrowLeft)) {
            if let Some(pid) = prev_clip_id {
                if try_nav_clip_id(ctx, state, pid, now_secs, has_unsaved_edits) {
                    return true;
                }
            }
        }
        if !modal_blocked && ctx.input(|i| i.key_pressed(Key::ArrowRight)) {
            if let Some(nid) = next_clip_id {
                if try_nav_clip_id(ctx, state, nid, now_secs, has_unsaved_edits) {
                    return true;
                }
            }
        }
        if !modal_blocked && ctx.input(|i| i.key_pressed(Key::Delete)) {
            if f.trashed {
                state.clean.forever = Some(crate::ui::clean::trash::Forever::Clip(clip.id));
                return false;
            }
            delete_clip_from_modal(ctx, state, clip.id, next_clip_id, prev_clip_id, now_secs);
            return true;
        }
        // One frame back or on, paused.
        let step = ctx.input(|i| i.key_pressed(Key::Period) as i32 - i.key_pressed(Key::Comma) as i32);
        if !modal_blocked && step != 0 {
            state.player.playing = false;
            let t = state.player.pos_secs + step as f32 / clip.fps.clamp(10, 240) as f32;
            scrub::drag(state, f, t.clamp(state.trim_start_secs, state.trim_end_secs));
        }
        let mut space_toggled = false;
        if !modal_blocked && ctx.input(|i| i.key_pressed(Key::Space)) {
            controls::toggle_play(state);
            space_toggled = true;
        }
        if space_toggled {
            ctx.data_mut(|d| {
                d.insert_temp(Id::new(("player_hud_active", clip.id)), now_secs);
            });
        }
    }
    false
}
