//! Switches for scripted UI checks (see `tools/shot.ps1`). Active in debug
//! builds, or in release builds when `REWIND_DEV=1` is set.
//!
//! | Variable              | Example            | Effect                              |
//! |-----------------------|--------------------|-------------------------------------|
//! | `REWIND_DEV_POS`      | `-3000,40`         | Window position; window opens without taking focus. |
//! | `REWIND_DEV_SIZE`     | `900x600`          | Window size. |
//! | `REWIND_DEV_TAB`      | `clips`            | `home`, `clips`, `favorites`, `settings`. |
//! | `REWIND_DEV_SETTINGS` | `storage`          | Settings category to open.          |
//! | `REWIND_DEV_VIEW`     | `trash`            | Library view: `favorites`, `trash` or `folder:<name>`. |
//! | `REWIND_DEV_CLIP`     | `0`                | Open the n-th newest clip.          |
//! | `REWIND_DEV_EDITOR`   | `1`                | Open the full editor for that clip. |
//! | `REWIND_DEV_HOVER`    | `0.6`              | Act as if the pointer hovered the trim strip there (0-1). |
//! | `REWIND_DEV_TRIM`     | `1`                | Open the clip already trimmed. |
//! | `REWIND_DEV_HUD`      | `1`                | Keep the player controls on screen. |
//! | `REWIND_DEV_SETUP`    | `0`                | Show first-run setup at this step (0-4). |
//! | `REWIND_DEV_FULL`     | `2`                | Open the clip and go fullscreen after that many seconds (stays off-screen). |
//! | `REWIND_DEV_MOTION`   | `0.4`              | Freeze the fullscreen motion there (0-1). |
//! | `REWIND_DEV_TOAST`    | `Clip deleted`     | Show this message at the bottom (a delete gets Undo). |
//! | `REWIND_DEV_ZOOM`     | `1`                | Keep the zoom notice on screen. |
//! | `REWIND_DEV_UPDATE`   | `9.0.0`            | Act as if this version was out. |
//! | `REWIND_DEV_BOOT`    | `C:/x/boot.txt`    | Write how long each step of opening the window took. |
//! | `REWIND_DEV_INPUT`    | `w 500;m 90 40;d;u;k S` | Pointer and keys for this window only, see [`Script`]. |
//! | `REWIND_DEV_POPOUT`   | `recorder`         | Open a top-bar pop-out: `recorder`, `clips`, `record` or `compress` (with a clip). |

pub use rewind::scripted::{window_pos, Script};
use rewind::scripted::var;

use crate::state::{NavTab, RewindUiState, SettingsCategory};

#[derive(Default)]
pub struct DevOverrides {
    tab: Option<NavTab>,
    settings: Option<SettingsCategory>,
    view: Option<crate::ui::clean::LibraryView>,
    clip: Option<usize>,
    editor: bool,
    setup: Option<usize>,
    popout: Option<String>,
    applied: bool,
    applied_at: f64,
    full_at: Option<f64>,
}

/// Notes the time since Windows started the program (`REWIND_DEV_BOOT`).
pub fn boot_mark(step: &str) {
    let Some(path) = var("REWIND_DEV_BOOT") else { return };
    use std::io::Write;
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(f, "{:>7.1} ms  {step}", rewind::win_ffi::process_age_ms());
    }
}

/// `REWIND_DEV_MAX=1`: start maximized.
pub fn maximized() -> bool {
    var("REWIND_DEV_MAX").is_some()
}

/// `REWIND_DEV_SIZE=900x600`: window size for this run.
pub fn window_size() -> Option<[f32; 2]> {
    let v = var("REWIND_DEV_SIZE")?;
    let (w, h) = v.split_once('x')?;
    Some([w.parse().ok()?, h.parse().ok()?])
}

/// `REWIND_DEV_HOVER=<0-1>`: where the trim strip pretends to be hovered.
pub fn strip_hover() -> Option<f32> {
    static AT: std::sync::OnceLock<Option<f32>> = std::sync::OnceLock::new();
    *AT.get_or_init(|| var("REWIND_DEV_HOVER").and_then(|s| s.parse().ok()))
}

/// `REWIND_DEV_MOTION=<0-1>`: freezes the fullscreen motion at that point.
pub fn motion_at() -> Option<f32> {
    static AT: std::sync::OnceLock<Option<f32>> = std::sync::OnceLock::new();
    *AT.get_or_init(|| var("REWIND_DEV_MOTION").and_then(|s| s.parse().ok()))
}

const HUD_PIN: &str = "dev_hud_pinned";

/// `REWIND_DEV_HUD=1`: the player controls stay up without a pointer.
pub fn hud_pinned(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp::<bool>(egui::Id::new(HUD_PIN))).unwrap_or(false)
}

impl DevOverrides {
    pub fn from_env() -> Self {
        use crate::ui::clean::LibraryView;
        let tab = var("REWIND_DEV_TAB").and_then(|s| match s.to_ascii_lowercase().as_str() {
            "home" => Some(NavTab::Home),
            "clips" | "library" => Some(NavTab::AllClips),
            "projects" => Some(NavTab::Projects),
            "favorites" => Some(NavTab::Favorites),
            "folders" => Some(NavTab::Folders),
            "settings" => Some(NavTab::Settings),
            _ => None,
        });
        let settings = var("REWIND_DEV_SETTINGS").and_then(|s| {
            SettingsCategory::ALL
                .into_iter()
                .find(|c| format!("{c:?}").eq_ignore_ascii_case(&s))
        });
        let view = var("REWIND_DEV_VIEW").and_then(|s| match s.as_str() {
            "favorites" => Some(LibraryView::Favorites),
            "trash" => Some(LibraryView::Trash),
            _ => s.strip_prefix("folder:").map(|n| LibraryView::Folder(n.to_owned())),
        });
        Self {
            tab,
            settings,
            view,
            clip: var("REWIND_DEV_CLIP").and_then(|s| s.parse().ok()),
            editor: var("REWIND_DEV_EDITOR").is_some(),
            setup: var("REWIND_DEV_SETUP").and_then(|s| s.parse().ok()),
            popout: var("REWIND_DEV_POPOUT"),
            applied: false,
            applied_at: 0.0,
            full_at: None,
        }
    }

    fn later(&mut self, ctx: &egui::Context, state: &mut RewindUiState, now: f64) {
        if let Some(msg) = var("REWIND_DEV_TOAST") {
            if msg.starts_with("Clip deleted") {
                state.snapshot.pending_undo_clip_id = Some(-1);
            }
            state.status_banner = Some((msg, now));
        }
        if let Some(v) = var("REWIND_DEV_UPDATE") {
            let info = rewind::updater::ReleaseInfo { tag_name: format!("v{v}"), version: v, ..Default::default() };
            state.update_status = crate::state::UpdateStatus::Available(info);
        }
        if var("REWIND_DEV_ZOOM").is_some() {
            crate::ui::hold_zoom_notice(ctx);
        }
        if let Some(wait) = self.full_at {
            if now - self.applied_at >= wait {
                self.full_at = None;
                state.modal_fullscreen = true;
            }
            ctx.request_repaint();
        }
    }

    /// Call every frame; applies one-shot overrides once the library loaded.
    pub fn apply(&mut self, ctx: &egui::Context, state: &mut RewindUiState, now_secs: f64) {
        if self.applied {
            self.later(ctx, state, now_secs);
            return;
        }
        if !state.snapshot_loaded {
            return;
        }
        self.applied = true;
        self.applied_at = now_secs;
        self.full_at = var("REWIND_DEV_FULL").and_then(|s| s.parse().ok());
        if let Some([x, y]) = window_pos() {
            let _ = rewind::win_ffi::FULLSCREEN_AT.set((x as i32, y as i32));
        }
        if var("REWIND_DEV_HUD").is_some() {
            ctx.data_mut(|d| d.insert_temp(egui::Id::new(HUD_PIN), true));
        }
        if let Some(tab) = self.tab {
            state.navigate(tab);
        }
        match self.popout.as_deref() {
            Some("recorder") => state.clean.recorder_open = true,
            Some("clips") => state.clean.clips_open = true,
            Some("record") => state.clean.record_open = true,
            Some("updates") => state.clean.updates_open = true,
            Some("compress") => {}
            _ => {}
        }
        if let Some(step) = self.setup {
            state.force_onboarding_preview = true;
            state.onboarding_step = step;
        }
        if let Some(cat) = self.settings {
            state.settings_category = cat;
            state.settings_tab = var("REWIND_DEV_SETTINGS_TAB").and_then(|s| s.parse().ok()).unwrap_or(0);
        }
        if let Some(view) = self.view.take() {
            state.clean.view = view;
        }
        if let Some(n) = self.clip {
            let mut clips: Vec<_> = state.snapshot.clips.iter().collect();
            clips.sort_by_key(|c| std::cmp::Reverse(c.created_at_unix));
            if let Some(clip) = clips.get(n).map(|c| (*c).clone()) {
                if self.editor {
                    crate::ui::editor::open(ctx, state, &clip);
                    return;
                }
                state.open_clip_modal_with_ctx(ctx, &clip, now_secs);
                if var("REWIND_DEV_TRIM").is_some() {
                    state.trim_start_secs = clip.duration_secs * 0.2;
                }
                state.compress_open = self.popout.as_deref() == Some("compress");
            }
        }
    }
}
