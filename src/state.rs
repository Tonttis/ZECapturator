use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::thread;

use egui::{ColorImage, TextureHandle, TextureOptions};
use image::imageops::FilterType;

use rewarp::app_icon::render_icon_rgba;
use rewarp::capture::HardwareInfo;
use rewarp::config::AppConfig;
use rewarp::local_game_icons::{is_fetchable_game, resolve_local_icon};
use rewarp::ipc::{ensure_daemon_running, send_request, DaemonSnapshot, IpcRequest, IpcResponse};
use rewarp::library::{ClipRecord, ExternalClipSource};
use rewarp::player::VideoDecoder;
use rewarp::transcoder::CompressOptions;
use rewarp::updater::{check_latest_release, download_and_launch_installer, ReleaseInfo};
use rewarp::win_ffi::{set_window_icon, unix_now_secs};

mod nav;
mod pictures;
mod player;
mod recorder;
mod viewer;

pub use player::Player;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NavTab {
    Home,
    Screenshots,
    AllClips,
    Projects,
    Favorites,
    Folders,
    Settings,
}

impl NavTab {
    pub fn as_str(self) -> &'static str {
        match self {
            NavTab::Home => "home",
            NavTab::Screenshots => "screenshots",
            NavTab::AllClips => "all_clips",
            NavTab::Projects => "projects",
            NavTab::Favorites => "favorites",
            NavTab::Folders => "folders",
            NavTab::Settings => "settings",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortOrder {
    Newest,
    Oldest,
    Longest,
}

impl SortOrder {
    pub const ALL: [SortOrder; 3] = [SortOrder::Newest, SortOrder::Oldest, SortOrder::Longest];

    pub fn label(self) -> &'static str {
        match self {
            SortOrder::Newest => "Newest",
            SortOrder::Oldest => "Oldest",
            SortOrder::Longest => "Longest",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RebindTarget {
    None,
    SaveClip,
    ToggleMic,
    AddBookmark,
    ToggleRecording,
    ToggleReplay,
    Screenshot,
    PushToTalk,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsCategory {
    Capture,
    Clipping,
    Screen,
    Audio,
    Hotkeys,
    Games,
    Detection,
    Triggers,
    Storage,
    General,
    Fireshare,
    About,
}

impl SettingsCategory {
    pub const ALL: [Self; 12] = [
        Self::Capture,
        Self::Clipping,
        Self::Screen,
        Self::Audio,
        Self::Hotkeys,
        Self::Games,
        Self::Detection,
        Self::Triggers,
        Self::Storage,
        Self::General,
        Self::Fireshare,
        Self::About,
    ];
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateStatus {
    Idle,
    Checking,
    UpToDate,
    Available(ReleaseInfo),
    Downloading(ReleaseInfo),
    Error(ReleaseInfo, String),
    CheckFailed(String),
}

pub struct RewarpUiState {
    pub snapshot: DaemonSnapshot,
    pub daemon_connected: bool,
    pub snapshot_loaded: bool,
    pub daemon_connecting_since: Option<f64>,
    pub last_poll_secs: f64,

    pub active_tab: NavTab,
    pub history: Vec<NavTab>,
    pub history_idx: usize,

    pub search_query: String,
    pub sort_order: SortOrder,
    pub rebind_target: RebindTarget,
    pub custom_game_input: String,
    pub ignored_game_input: String,
    pub running_window_apps: Vec<rewarp::game_detector::RunningWindowApp>,

    pub thumb_cache: HashMap<String, Option<TextureHandle>>,
    thumb_lru: std::collections::VecDeque<String>,
    thumb_inflight: HashSet<String>,
    thumb_rx: Receiver<(String, Option<ColorImage>)>,
    thumb_tx: Sender<(String, Option<ColorImage>)>,
    reveal_rx: Receiver<bool>,
    pub reveal_tx: Sender<bool>,

    pub selected_clip_id: Option<i64>,
    pub modal_opened_at: f64,
    pub modal_fullscreen: bool,
    pub app_fullscreen: bool,
    /// The window should be maximized (or not) before the next frame.
    pub want_maximized: Option<bool>,
    pub viewport_fullscreen_applied: bool,
    /// Going in or out of fullscreen, while it shows.
    pub full_motion: Option<crate::ui::FullMotion>,
    pub cover: crate::ui::Cover,
    pub modal_blur_tex: Option<TextureHandle>,
    pub modal_blur_requested_at: Option<f64>,
    pub selected_clips: Vec<i64>,
    pub clip_select_anchor: Option<usize>,
    pub bulk_delete_confirm: bool,
    pub bulk_export_rx: Option<Receiver<(usize, usize)>>,
    pub show_close_recording_notice: bool,
    pub allow_close_now: bool,
    pub last_seen_auto_close_counter: u64,
    pub should_auto_close_now: bool,
    /// "Quit Rewarp" was chosen in the tray menu.
    pub quit: Arc<AtomicBool>,
    pub player: Player,
    pub clip_opened_at: f64,
    pub trim_start_secs: f32,
    pub trim_end_secs: f32,
    pub rename_buf: String,
    pub rename_editing: bool,
    pub editor_rename_just_opened: bool,
    pub rename_modal_clip: Option<(i64, String)>,
    pub rename_modal_just_opened: bool,
    /// The video editor, while it is open.
    pub editor: Option<Box<crate::ui::editor::Editor>>,
    /// An edit being made into a new clip.
    pub editor_save: Option<crate::ui::editor::SaveJob>,
    pub edit_muted_tracks: Vec<usize>,
    pub edit_discard_prompt_open: bool,
    /// Clip to open once the discard prompt is confirmed (next / previous).
    pub discard_then_open: Option<i64>,
    /// Pictures of the open clip for its trim strip.
    pub film: crate::ui::FilmCache,
    /// Pictures for dragging and hovering along the open clip.
    pub scrub: crate::ui::ScrubView,
    /// Slide from one clip to the next, while it runs.
    pub swap: Option<crate::ui::ClipSwap>,
    /// Result of an edited copy being made in the background.
    pub copy_rx: Option<Receiver<Result<(), String>>>,
    pub trim_replace_confirm: Option<i64>,

    window_icon_set: bool,
    pub app_icon_texture: Option<TextureHandle>,
    game_icon_cache: HashMap<String, Option<crate::game_icon::GameIcon>>,
    game_icon_inflight: HashSet<String>,
    /// Games whose last lookup found no icon, and when.
    game_icon_missed: HashMap<String, std::time::Instant>,
    game_icon_rx: Receiver<(String, Option<ColorImage>)>,
    game_icon_tx: Sender<(String, Option<ColorImage>)>,

    pub pending_config_update: Option<AppConfig>,
    pub pending_config_at: f64,

    pub status_banner: Option<(String, f64)>,

    pub update_status: UpdateStatus,
    pub manual_update_check: bool,
    update_checked_at: std::time::Instant,
    update_rx: Option<Receiver<Result<Option<ReleaseInfo>, String>>>,
    install_rx: Option<Receiver<Result<(), String>>>,
    pub export_progress: Option<Arc<AtomicU32>>,
    pub export_cancel: Option<Arc<AtomicBool>>,
    export_rx: Option<Receiver<Result<(PathBuf, u64), String>>>,
    /// The "Compress" card of the viewer is open.
    pub compress_open: bool,
    pub onboarding_step: usize,
    pub force_onboarding_preview: bool,
    pub settings_category: SettingsCategory,
    /// Which tab of the settings page is open.
    pub settings_tab: usize,
    pub settings_search: String,
    pub external_sources: Vec<ExternalClipSource>,
    pub external_selected: Vec<bool>,
    pub external_move_files: bool,
    pub external_scan_done: bool,
    pub show_import_modal: bool,
    pub external_preview_idx: Option<usize>,

    ipc_tx: Sender<IpcRequest>,
    ipc_rx: Receiver<Result<IpcResponse, String>>,
    pub snapshot_inflight: Arc<AtomicBool>,
    pub ipc_mutations_inflight: Arc<AtomicU32>,

    /// Bumped whenever the clip list changes, so views can cache derived lists.
    pub clips_rev: u64,
    /// State for the Clean interface (see `ui::clean`).
    pub clean: crate::ui::clean::CleanState,
    /// Until this time, the daemon's generic "Settings applied" reply is not
    /// shown (used when a config change is a side effect, e.g. folders).
    pub quiet_config_toast_until: f64,
    /// Last time we tried to start a missing daemon (see `poll`).
    daemon_kick_at: f64,
    /// Audio tracks of the open clip: (clip id, decoder generation, tracks).
    audio_tracks_cache: Option<(i64, u64, Arc<Vec<rewarp::player::AudioTrackInfo>>)>,
}

impl RewarpUiState {
    pub fn connect_and_init() -> Self {
        let known = rewarp::ipc::current_snapshot();
        if known.is_none() {
            thread::spawn(ensure_daemon_running);
        }
        let mut state = Self::new(known);
        state.trigger_update_check(false);
        state
    }

    /// `known`: the recorder's state, if it answered already.
    fn new(known: Option<DaemonSnapshot>) -> Self {
        let connected = known.is_some();
        let snapshot = known.unwrap_or_else(empty_snapshot);
        let last_seen_auto_close_counter = snapshot.auto_close_ui_counter;
        let (req_tx, req_rx) = mpsc::channel::<IpcRequest>();
        let (res_tx, res_rx) = mpsc::channel::<Result<IpcResponse, String>>();
        let (game_icon_tx, game_icon_rx) = mpsc::channel::<(String, Option<ColorImage>)>();
        let (thumb_tx, thumb_rx) = mpsc::channel::<(String, Option<ColorImage>)>();
        let (reveal_tx, reveal_rx) = mpsc::channel::<bool>();
        let snapshot_inflight = Arc::new(AtomicBool::new(false));
        let ipc_mutations_inflight = Arc::new(AtomicU32::new(0));
        thread::spawn({
            let (asking, changing) = (snapshot_inflight.clone(), ipc_mutations_inflight.clone());
            move || {
                for request in req_rx {
                    let answer = send_request(&request);
                    if request.is_question() {
                        asking.store(false, Ordering::Release);
                    } else {
                        changing.fetch_sub(1, Ordering::AcqRel);
                    }
                    if res_tx.send(answer).is_err() {
                        break;
                    }
                }
            }
        });

        let init_tab = NavTab::Home;
        Self {
            clips_rev: 1,
            clean: Default::default(),
            quiet_config_toast_until: 0.0,
            daemon_kick_at: 0.0,
            audio_tracks_cache: None,
            snapshot,
            daemon_connected: connected,
            snapshot_loaded: connected,
            last_poll_secs: 0.0,
            snapshot_inflight,
            ipc_mutations_inflight,

            active_tab: init_tab,
            history: vec![init_tab],
            history_idx: 0,

            search_query: String::new(),
            sort_order: SortOrder::Newest,
            rebind_target: RebindTarget::None,
            custom_game_input: String::new(),
            ignored_game_input: String::new(),
            running_window_apps: Vec::new(),

            thumb_cache: HashMap::new(),
            thumb_lru: std::collections::VecDeque::with_capacity(256),
            thumb_inflight: HashSet::new(),
            thumb_rx,
            thumb_tx,
            reveal_rx,
            reveal_tx,

            selected_clip_id: None,
            modal_opened_at: 0.0,
            modal_fullscreen: false,
            app_fullscreen: false,
            want_maximized: None,
            viewport_fullscreen_applied: false,
            full_motion: None,
            cover: crate::ui::Cover::default(),
            selected_clips: Vec::new(),
            clip_select_anchor: None,
            bulk_delete_confirm: false,
            bulk_export_rx: None,
            show_close_recording_notice: false,
            allow_close_now: false,
            last_seen_auto_close_counter,
            should_auto_close_now: false,
            quit: Arc::default(),
            player: Player::default(),
            clip_opened_at: 0.0,
            trim_start_secs: 0.0,
            trim_end_secs: 1.0,
            rename_buf: String::new(),
            rename_editing: false,
            editor_rename_just_opened: false,
            rename_modal_clip: None,
            rename_modal_just_opened: false,
            editor: None,
            editor_save: None,
            edit_muted_tracks: Vec::new(),
            edit_discard_prompt_open: false,
            discard_then_open: None,
            film: Default::default(),
            scrub: Default::default(),
            swap: None,
            copy_rx: None,
            trim_replace_confirm: None,
            modal_blur_tex: None,
            modal_blur_requested_at: None,

            window_icon_set: false,
            app_icon_texture: None,
            game_icon_cache: HashMap::new(),
            game_icon_inflight: HashSet::new(),
            game_icon_missed: HashMap::new(),
            game_icon_rx,
            game_icon_tx,

            daemon_connecting_since: None,
            pending_config_update: None,
            pending_config_at: 0.0,

            status_banner: None,
            update_status: UpdateStatus::Idle,
            manual_update_check: false,
            update_checked_at: std::time::Instant::now(),
            update_rx: None,
            install_rx: None,
            export_progress: None,
            export_cancel: None,
            export_rx: None,
            compress_open: false,
            onboarding_step: 0,
            force_onboarding_preview: false,
            settings_category: SettingsCategory::Capture,
            settings_tab: 0,
            settings_search: String::new(),
            external_sources: Vec::new(),
            external_selected: Vec::new(),
            external_move_files: false,
            external_scan_done: false,
            show_import_modal: false,
            external_preview_idx: None,
            ipc_tx: req_tx,
            ipc_rx: res_rx,
        }
    }

    /// Opens the folder picker owned by the UI window (modal, always on top of
    /// the app) and hands the chosen folder to the daemon.
    pub fn pick_clips_folder(&mut self, now_secs: f64) {
        let current = self.snapshot.config.clips_folder.clone();
        if let Some(path) = rewarp::win_ffi::pick_folder_dialog(&current) {
            self.dispatch_ipc(IpcRequest::SetClipsFolder { path }, now_secs);
        }
    }

    pub fn should_show_bulk_action_bar(&self, modal_blocking: bool) -> bool {
        !self.selected_clips.is_empty() && !modal_blocking
    }

    pub fn clear_clip_selection(&mut self) {
        self.selected_clips.clear();
        self.clip_select_anchor = None;
        self.bulk_delete_confirm = false;
    }

    pub fn clip_selected(&self, id: i64) -> bool {
        self.selected_clips.contains(&id)
    }

    pub fn toggle_clip_selection(&mut self, id: i64, idx: usize) {
        if let Some(pos) = self.selected_clips.iter().position(|x| *x == id) {
            self.selected_clips.remove(pos);
        } else {
            self.selected_clips.push(id);
        }
        self.clip_select_anchor = Some(idx);
        self.bulk_delete_confirm = false;
    }

    /// Looks for a new version now and then while the window stays open.
    pub fn look_for_updates(&mut self) {
        const AGAIN: std::time::Duration = std::time::Duration::from_secs(4 * 3600);
        let resting = matches!(self.update_status, UpdateStatus::Idle | UpdateStatus::UpToDate | UpdateStatus::CheckFailed(_));
        if resting && self.update_checked_at.elapsed() >= AGAIN {
            self.trigger_update_check(false);
        }
    }

    pub fn trigger_update_check(&mut self, manual: bool) {
        self.update_checked_at = std::time::Instant::now();
        self.manual_update_check = manual;
        self.update_status = UpdateStatus::Checking;
        let (tx, rx) = mpsc::channel();
        self.update_rx = Some(rx);
        let token = self.snapshot.config.github_token.clone();
        thread::spawn(move || {
            rewarp::updater::remove_old_downloads();
            let _ = tx.send(check_latest_release(Some(&token)));
        });
    }

    pub fn start_update_install(&mut self, info: ReleaseInfo) {
        self.update_status = UpdateStatus::Downloading(info.clone());
        let (tx, rx) = mpsc::channel();
        self.install_rx = Some(rx);
        thread::spawn(move || {
            let res = download_and_launch_installer(&info);
            let _ = tx.send(res);
        });
    }

    pub fn filtered_clips(&self) -> Vec<&ClipRecord> {
        let query = self.search_query.trim().to_ascii_lowercase();
        let mut out: Vec<&ClipRecord> = self
            .snapshot
            .clips
            .iter()
            .filter(|clip| {
                if self.active_tab == NavTab::Favorites && !clip.favorite {
                    return false;
                }
                if !query.is_empty() {
                    let in_title = clip.title.to_ascii_lowercase().contains(&query);
                    let in_game = clip.game.to_ascii_lowercase().contains(&query);
                    if !in_title && !in_game {
                        return false;
                    }
                }
                true
            })
            .collect();

        match self.sort_order {
            SortOrder::Newest => out.sort_by(|a, b| {
                b.created_at_unix
                    .cmp(&a.created_at_unix)
                    .then_with(|| b.id.cmp(&a.id))
            }),
            SortOrder::Oldest => out.sort_by(|a, b| {
                a.created_at_unix
                    .cmp(&b.created_at_unix)
                    .then_with(|| a.id.cmp(&b.id))
            }),
            SortOrder::Longest => out.sort_by(|a, b| {
                b.duration_secs
                    .total_cmp(&a.duration_secs)
                    .then_with(|| b.created_at_unix.cmp(&a.created_at_unix))
            }),
        }
        out
    }

    pub fn is_eco_active(&self) -> bool {
        rewarp::capture::is_eco_active(&self.snapshot.config, &self.snapshot.hardware)
    }

    /// Whether another program holds this hotkey.
    pub fn hotkey_taken(&self, combo: &str) -> bool {
        self.snapshot.taken_hotkeys.iter().any(|t| t == combo)
    }

    /// A clip of the library or the Trash.
    pub fn any_clip(&self, id: i64) -> Option<&ClipRecord> {
        self.snapshot.clips.iter().chain(&self.snapshot.trashed_clips).find(|c| c.id == id)
    }

    pub fn apply_rebind(&mut self, combo: String, now_secs: f64) {
        match self.rebind_target {
            RebindTarget::SaveClip => self.snapshot.config.hotkey_save_clip = combo,
            RebindTarget::ToggleMic => self.snapshot.config.hotkey_toggle_mic = combo,
            RebindTarget::AddBookmark => self.snapshot.config.hotkey_add_bookmark = combo,
            RebindTarget::ToggleRecording => self.snapshot.config.hotkey_toggle_recording = combo,
            RebindTarget::ToggleReplay => self.snapshot.config.hotkey_toggle_replay = combo,
            RebindTarget::Screenshot => self.snapshot.config.hotkey_screenshot = combo,
            RebindTarget::PushToTalk => self.snapshot.config.hotkey_push_to_talk = combo,
            RebindTarget::None => return,
        }
        self.rebind_target = RebindTarget::None;
        self.push_config_update(now_secs);
    }

    pub fn used_storage_gb(&self) -> f32 {
        self.snapshot.used_storage_bytes as f32 / (1024.0 * 1024.0 * 1024.0)
    }

    pub fn format_relative_unix(unix_secs: i64) -> String {
        let delta = (unix_now_secs() - unix_secs).max(0);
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
}

fn empty_snapshot() -> DaemonSnapshot {
    DaemonSnapshot {
        clips_rev: 0,
        clips_omitted: false,
        last_screenshot_path: None,
        taken_hotkeys: Vec::new(),
        running_games: Vec::new(),
        preferred_game: None,
        last_backup_unix: 0,
        backups_rev: 0,
        marker_infos: Vec::new(),
        trashed_clips: Vec::new(),
        config: AppConfig::load_from_dir(&AppConfig::app_data_dir()),
        hardware: HardwareInfo::default(),
        replay_on: false,
        capture_active: false,
        active_game: None,
        manual_source: None,
        recording_countdown: 0,
        ring_buffer_bytes: 0,
        clips: Vec::new(),
        used_storage_bytes: 0,
        audio_outputs: vec!["Default System Output".to_owned()],
        audio_inputs: vec!["Default Input Device".to_owned()],
        recent_events: Vec::new(),
        pending_undo_clip_id: None,
        daemon_ram_mb: 0.0,
        clip_flash_counter: 0,
        auto_close_ui_counter: 0,
        daemon_pid: 0,
        daemon_version: env!("CARGO_PKG_VERSION").to_owned(),
        recording_active: false,
        recording_elapsed_secs: 0,
        recording_target_name: None,
        active_audio_apps: Vec::new(),
    }
}
