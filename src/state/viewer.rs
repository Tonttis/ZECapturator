//! The open clip: its sound tracks, bookmarks and exports.

use super::*;

impl RewarpUiState {
    pub fn effective_muted_tracks(&self, track_count: usize) -> Vec<usize> {
        self.edit_muted_tracks.iter().copied().filter(|i| *i < track_count).collect()
    }

    /// Volumes of the open clip's tracks that are not at their own level: the
    /// ones left out.
    pub fn active_stem_gains_vec(&self, track_count: usize) -> Vec<(usize, f32)> {
        self.effective_muted_tracks(track_count).into_iter().map(|i| (i, 0.0)).collect()
    }

    /// Makes a copy of the clip that fits the size in `o`, with the trim and the
    /// editor's changes, and puts it on the clipboard when done.
    pub fn start_compress(&mut self, clip: &ClipRecord, o: CompressOptions, trim_range: Option<(f32, f32)>, now_secs: f64) {
        if self.export_progress.is_some() {
            self.status_banner = Some(("Already compressing a clip".to_owned(), now_secs));
            return;
        }
        let src_path = PathBuf::from(&clip.file_path);
        let out_path = rewarp::transcoder::compress_path(&clip.title, clip.id, o);
        let dur_hint = clip.duration_secs;
        let track_cnt = self
            .player.decoder
            .as_ref()
            .map(|d| d.audio_tracks().len())
            .unwrap_or(0);
        // The editor's changes count only when it is showing this clip;
        // otherwise a previous clip's edits would leak into the export.
        let editor_edits = self.selected_clip_id == Some(clip.id);
        let (muted_tracks, track_volumes) = if editor_edits {
            (self.effective_muted_tracks(track_cnt), self.active_stem_gains_vec(track_cnt))
        } else {
            Default::default()
        };
        // The encoder knows a trim range and per-track volumes. Anything else
        // is cut losslessly into a temporary file first, then encoded.
        let cut_first = track_cnt == 1 && !track_volumes.is_empty();
        let stem_gains = (track_cnt > 1 && !track_volumes.is_empty()).then(|| track_volumes.clone());
        let prog = Arc::new(AtomicU32::new(0));
        let prog_w = prog.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        let cancel_w = cancel.clone();
        let (tx, rx) = mpsc::channel();
        self.export_progress = Some(prog);
        self.export_cancel = Some(cancel);
        self.export_rx = Some(rx);
        let (start_secs, end_secs) = match trim_range {
            Some((s, e)) if e > s => (s, e),
            _ => (0.0, clip.duration_secs.max(0.1)),
        };

            thread::spawn(move || {
                let encode = |src: &Path, range, dur, gains: Option<&[(usize, f32)]>| {
                    rewarp::transcoder::compress(src, &out_path, o, range, dur, &prog_w, &cancel_w, gains)
                };
                let res = if cut_first {
                    let spec = rewarp::remuxer::ClipEditSpec {
                        start_secs,
                        end_secs,
                        cut_ranges: &[],
                        muted_audio_tracks: &muted_tracks,
                        audio_mute_ranges: &[],
                        track_volumes: &track_volumes,
                        cancel: Some(&cancel_w),
                    };
                    let tmp = out_path.with_extension("cut.mp4");
                    let res = rewarp::remuxer::edit_mp4_lossless(&src_path, &tmp, &spec)
                        .and_then(|meta| encode(&tmp, None, meta.duration_secs, None));
                    let _ = std::fs::remove_file(&tmp);
                    res
                } else {
                    encode(&src_path, trim_range, dur_hint, stem_gains.as_deref())
                };
                let _ = tx.send(res);
            });
    }

    pub fn cancel_export(&mut self, now_secs: f64) {
        if let Some(cancel) = self.export_cancel.take() {
            cancel.store(true, Ordering::Release);
        }
        self.export_progress = None;
        self.export_rx = None;
        self.status_banner = Some(("Stopped".to_owned(), now_secs));
    }

    /// Shows a clip in the viewer, also when that is open already.
    pub fn open_clip_modal_with_ctx(&mut self, ctx: &egui::Context, clip: &ClipRecord, now_secs: f64) {
        if self.selected_clip_id.is_none() {
            self.modal_blur_tex = None;
            self.modal_blur_requested_at = None;
            self.modal_opened_at = now_secs;
        }
        self.selected_clip_id = Some(clip.id);
        self.clean.clip_menu = None;
        self.clean.hover = None;
        self.audio_tracks_cache = None;
        self.clip_opened_at = now_secs;
        self.trim_start_secs = 0.0;
        self.trim_end_secs = clip.duration_secs.max(0.5);
        self.rename_buf = clip.title.clone();
        self.rename_editing = false;
        self.edit_muted_tracks.clear();
        self.edit_discard_prompt_open = false;
        self.trim_replace_confirm = None;
        self.modal_fullscreen = false;
        self.scrub.clear();
        self.player.open(clip, self.snapshot.config.autoplay_clips, ctx);
    }

    /// Audio tracks of the open clip. Copies the track list (with waveform
    /// peaks) out of the decoder only when it changes, not every frame.
    pub fn audio_tracks_cached(&mut self, clip_id: i64) -> Arc<Vec<rewarp::player::AudioTrackInfo>> {
        let Some(d) = &self.player.decoder else {
            return Arc::default();
        };
        let gen = d.audio_tracks_gen();
        if let Some((id, g, tracks)) = &self.audio_tracks_cache {
            if *id == clip_id && *g == gen {
                return tracks.clone();
            }
        }
        let tracks = Arc::new(d.audio_tracks());
        self.audio_tracks_cache = Some((clip_id, gen, tracks.clone()));
        tracks
    }

    pub fn close_clip_modal(&mut self) {
        self.player.close();
        self.scrub.clear();
        self.film.clear();
        self.selected_clip_id = None;
        self.clean.clip_menu = None;
        self.compress_open = false;
        self.modal_fullscreen = false;
        self.modal_blur_tex = None;
        self.modal_blur_requested_at = None;
        rewarp::win_ffi::trim_working_set();
    }

    /// Bookmarks of the open clip, in seconds.
    pub fn open_clip_bookmarks(&self) -> Vec<f32> {
        let open = self.selected_clip_id.and_then(|id| self.any_clip(id));
        open.map(|c| c.bookmarks_ms.iter().map(|ms| *ms as f32 / 1000.0).collect()).unwrap_or_default()
    }

    /// What happened in the open clip — kills, deaths, flashes — in seconds.
    /// Marks this build does not know are left out.
    pub fn open_clip_events(&self) -> Vec<(rewarp::clip_event::EventKind, f32)> {
        let open = self.selected_clip_id.and_then(|id| self.any_clip(id));
        open.map(|c| {
            c.events
                .iter()
                .filter_map(|e| e.kind().map(|k| (k, e.at_ms as f32 / 1000.0)))
                .collect()
        })
        .unwrap_or_default()
    }
}
