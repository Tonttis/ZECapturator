//! Turns captured footage into clips in the library: the replay buffer on a
//! key press, and recordings from their spool file. Must not hold the core
//! lock while it writes files.

use super::*;
use rewarp::clip_event::{ClipEvent, EventKind};
use rewarp::recorder::{
    check_recording_packets, read_spool_meta, read_spool_parts, remove_spool, update_spool_meta, RecordingCheck, SpoolMeta,
};
use rewarp::remuxer::{mux_packets_to_file, probe_mp4_metadata, Mp4Metadata};
use rewarp::ring_buffer::{useful_parts, FootagePart, Gaps};

/// Footage can still be saved this long after capture ended (the game was
/// closed); after that it is dropped to free the memory.
pub(super) const KEEP_FOOTAGE_SECS: i64 = 120;

/// How long a save waits for the first picture when capture only just started.
const WAIT_FOR_VIDEO: Duration = Duration::from_secs(3);

pub(super) static SAVE_IN_FLIGHT: AtomicBool = AtomicBool::new(false);

struct SaveInFlightGuard;
impl Drop for SaveInFlightGuard {
    fn drop(&mut self) {
        SAVE_IN_FLIGHT.store(false, Ordering::Release);
    }
}

pub(super) fn trigger_save_clip(core: &Arc<Mutex<DaemonCore>>) -> Result<String, String> {
    trigger_save_clip_post(core, None)
}

/// Saves the replay buffer as a clip. `post_override` replaces the configured
/// post-buffer; in-game triggers use it to keep the moment in the clip.
pub(super) fn trigger_save_clip_post(core: &Arc<Mutex<DaemonCore>>, post_override: Option<u32>) -> Result<String, String> {
    if SAVE_IN_FLIGHT
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return Err("Save already in progress".to_owned());
    }
    let save_guard = SaveInFlightGuard;
    let post_secs = {
        let mut guard = core.lock().map_err(|_| "Mutex poisoned".to_owned())?;
        if !guard.config.replay_on {
            return Err("Replay is Off — turn Replay On to save clips.".to_owned());
        }
        if !guard.has_capture_source() && !guard.has_recent_footage() {
            return Err("No capture source active — launch a game or select Desktop.".to_owned());
        }
        let post_secs = post_override.unwrap_or(guard.live_config().clip_post_buffer_secs).min(15);
        if post_secs > 0 {
            guard.clip_flash_counter += 1;
            guard.push_event(format!("Capturing {post_secs}s post-clip..."));
        }
        post_secs
    };

    if post_secs > 0 {
        play(Chime::Clip);
        let core_bg = core.clone();
        thread::spawn(move || {
            let _guard = save_guard;
            thread::sleep(Duration::from_secs(post_secs as u64));
            if let Err(err) = save_clip_immediate(&core_bg) {
                if let Ok(mut g) = core_bg.lock() {
                    g.push_event(format!("Save failed: {err}"));
                }
            }
        });
        return Ok(format!("Saving clip in {post_secs}s..."));
    }

    if let Ok(mut g) = core.lock() {
        g.clip_flash_counter += 1;
    }
    play(Chime::Clip);
    let core_bg = core.clone();
    thread::spawn(move || {
        let _guard = save_guard;
        if let Err(err) = save_clip_immediate(&core_bg) {
            if let Ok(mut g) = core_bg.lock() {
                g.push_event(format!("Save failed: {err}"));
            }
        }
    });
    Ok("Saving clip...".to_owned())
}

/// A trigger clip: waits the post-buffer so the moment stays in, then saves it
/// under `title` with the event's chime. `events` are the recent game moments
/// (kind, unix seconds); the trim stamps the ones that land in the kept footage
/// into the clip's timeline. Runs on the trigger queue thread, so it may block;
/// it never holds the core lock while it waits or writes.
pub(super) fn trigger_save_clip_event(
    core: &Arc<Mutex<DaemonCore>>,
    post: u32,
    title: &str,
    chime: Chime,
    place: Option<&str>,
    kills: &[i64],
    events: &[(EventKind, i64)],
) -> Result<(), String> {
    if SAVE_IN_FLIGHT
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return Err("Save already in progress".to_owned());
    }
    // Held until the save has started; released when this returns.
    let _save_guard = SaveInFlightGuard;
    let post_secs = {
        let mut guard = core.lock().map_err(|_| "Mutex poisoned".to_owned())?;
        if !guard.config.replay_on {
            return Err("Replay is Off — turn Replay On to save clips.".to_owned());
        }
        if !guard.has_capture_source() && !guard.has_recent_footage() {
            return Err("No capture source active — launch a game or select Desktop.".to_owned());
        }
        let post_secs = post.min(15);
        if post_secs > 0 {
            guard.clip_flash_counter += 1;
            guard.push_event(format!("Capturing {post_secs}s post-clip..."));
        }
        post_secs
    };
    if post_secs > 0 {
        thread::sleep(Duration::from_secs(post_secs as u64));
    }
    play(chime);
    let core_bg = core.clone();
    let title = title.to_owned();
    let place = place.map(str::to_owned);
    let kills = kills.to_vec();
    let events = events.to_vec();
    save_clip_immediate_named(&core_bg, Some(title), place, kills, events, post_secs)?;
    Ok(())
}

/// Where a clip goes and what it is called.
struct ClipInfo<'a> {
    path: &'a Path,
    title: &'a str,
    game: &'a str,
    container: rewarp::config::ContainerFormat,
    separate_audio: bool,
    created_unix: i64,
    /// The timeline moments stamped into this clip.
    events: &'a [ClipEvent],
}

impl DaemonCore {
    pub(super) fn has_capture_source(&self) -> bool {
        self.active_game.is_some() || self.manual_source.as_deref() == Some("Desktop")
    }

    /// Whether the replay buffer holds something from just now, also when
    /// nothing is being captured any more.
    pub(super) fn has_recent_footage(&self) -> bool {
        let end = self.packet_sink.lock().ok().and_then(|s| s.ring_buffer.video_end_100ns());
        end.is_some_and(|end| qpc_now_100ns() - end < KEEP_FOOTAGE_SECS * 10_000_000)
    }
}

pub(super) fn save_clip_immediate(core: &Arc<Mutex<DaemonCore>>) -> Result<(), String> {
    save_clip_immediate_named(core, None, None, Vec::new(), Vec::new(), 0)
}

/// Saves the replay buffer as clips right now. `title_override` names them
/// (trigger clips: "Kill (de_mirage)", "2K"...); without it the clip is named
/// after the game and the time, e.g. "Counter-Strike 2 2026-12-21 14:32".
/// `place` (the map and the game mode) goes into the file name; `kills` trims
/// the idle between them and keeps the tail of `post_secs` after the last one;
/// `events` are the recent game moments the trim stamps into the kept footage.
pub(super) fn save_clip_immediate_named(
    core: &Arc<Mutex<DaemonCore>>,
    title_override: Option<String>,
    place: Option<String>,
    kills: Vec<i64>,
    events: Vec<(EventKind, i64)>,
    post_secs: u32,
) -> Result<(), String> {
    let (packet_sink, cfg, game_name) = {
        let mut guard = core.lock().map_err(|_| "Mutex poisoned".to_owned())?;
        if !guard.has_capture_source() && !guard.has_recent_footage() {
            return Err("No capture source active — launch a game or select Desktop.".to_owned());
        }
        let game = guard
            .active_game
            .clone()
            .or_else(|| guard.manual_source.clone())
            .or_else(|| guard.last_captured_game.clone())
            .unwrap_or_else(|| "Desktop".to_owned());
        (guard.packet_sink.clone(), guard.live_config(), game)
    };

    // A kill clip reads the whole extended window and the trim cuts it down to
    // the kills; every other save takes the clip length that is set, not the
    // extended window.
    let window_secs = if kills.is_empty() {
        cfg.total_replay_window_secs()
    } else {
        cfg.replay_window_secs(true)
    };
    let started = Instant::now();
    let parts = loop {
        // Only a copy of the packet list is made under the lock.
        let footage = {
            let sink = packet_sink.lock().map_err(|_| "Packet sink lock poisoned".to_owned())?;
            sink.ring_buffer.has_keyframe().then(|| sink.ring_buffer.footage())
        };
        if let Some(footage) = footage {
            break useful_parts(footage.parts(window_secs));
        }
        if started.elapsed() > WAIT_FOR_VIDEO {
            break Vec::new();
        }
        thread::sleep(Duration::from_millis(35));
    };
    // A trigger clip keeps a window around each kill and cuts the idle
    // between them, joined back into one straight clip; the moments that land
    // in what is kept are stamped into it.
    let offset = rewarp::win_ffi::qpc_now_100ns() - unix_now_secs() * 10_000_000;
    let parts = trim_idle(
        parts,
        &kills,
        &events,
        i64::from(cfg.trigger_pre_roll_secs),
        i64::from(cfg.trigger_post_roll_secs),
        post_secs,
        offset,
    );
    if !kills.is_empty() {
        let kept: f64 = parts.iter().map(|p| p.part.secs()).sum();
        rewarp::log::info(
            "triggers",
            &format!("trim: {} kills -> {} parts, {:.1}s kept of the {}s window", kills.len(), parts.len(), kept, window_secs),
        );
    }
    let Some(newest_end) = parts.last().map(|p| p.part.end_100ns) else {
        return Err("Nothing recorded yet. Try again in a few seconds.".to_owned());
    };

    for p in parts.iter().map(|p| &p.part) {
        let count = |t: PacketTrack| p.packets.iter().filter(|x| x.track == t).count();
        rewarp::log::info("sound", &format!(
            "save_clip game=\"{game_name}\" dev=\"{}\" vol={} sep_tracks={} ext={} {}x{} {:.1}s of {window_secs}s pkts(vid={}, game_aud={}, mic_aud={})",
            cfg.game_audio_device,
            cfg.game_audio_volume,
            cfg.separate_audio_tracks,
            cfg.container.ext(),
            p.format.width,
            p.format.height,
            p.secs(),
            count(PacketTrack::Video),
            count(PacketTrack::GameAudio),
            count(PacketTrack::MicAudio),
        ));
    }

    let now = unix_now_secs();
    let core_bg = core.clone();
    let handle = thread::spawn(move || {
        let safe_game = rewarp::library::sanitize_filename(&game_name);
        let game_dir = PathBuf::from(&cfg.clips_folder).join(&safe_game);
        let files = parts.len();
        let tag = place.as_ref().map_or_else(String::new, |m| format!(" {}", rewarp::library::sanitize_filename(m)));
        for (i, trimmed) in parts.into_iter().enumerate() {
            // A trigger clip is named and dated by the save, not the trimmed
            // footage time; a manual clip keeps the footage's time.
            let created_unix = if title_override.is_some() {
                now
            } else {
                now - (newest_end - trimmed.part.end_100ns) / 10_000_000
            };
            let (path, ms, seq) = unique_clip_path(&game_dir, &safe_game, &tag, cfg.container.ext(), created_unix);
            let title = match &title_override {
                // A clip whose picture changed mid-way keeps the name, numbered.
                Some(base) if i > 0 => format!("{base} ({})", i + 1),
                Some(base) => base.clone(),
                None => made_up_title(&game_name, created_unix, ms, seq),
            };
            let info = ClipInfo {
                path: &path,
                title: &title,
                game: &game_name,
                container: cfg.container,
                separate_audio: cfg.separate_audio_tracks,
                created_unix,
                events: &trimmed.events,
            };
            let res = finalize_to_library(&core_bg, &trimmed.part, &info);
            if let Ok(mut g) = core_bg.lock() {
                match res {
                    Ok(()) => g.push_event(format!("Saved clip: {title}")),
                    Err(e) => g.push_event(format!("Clip save failed: {e}")),
                }
            }
        }
        if files > 1 {
            if let Ok(mut g) = core_bg.lock() {
                g.push_event(format!("The picture changed during this clip, so it was saved as {files} clips"));
            }
        }
    });
    if let Ok(mut g) = core.lock() {
        g.pending_finalizers.retain(|h| !h.is_finished());
        g.pending_finalizers.push(handle);
    }
    Ok(())
}

/// "Counter-Strike 2 2026-12-21 14:32"; falls back to a unique made-up name
/// when the clock cannot be read.
fn made_up_title(game: &str, created_unix: i64, ms: u32, seq: u64) -> String {
    match rewarp::win_ffi::local_datetime_parts(created_unix) {
        Some((y, mo, d, h, mi, _)) => format!("{game} {y:04}-{mo:02}-{d:02} {h:02}:{mi:02}"),
        None => format!("{game} Clip {created_unix}_{ms:03}_{seq}"),
    }
}

/// One piece of kept footage, with the timeline moments stamped into it.
pub(super) struct TrimmedPart {
    part: FootagePart,
    /// The moments that landed in what was kept, in ms from the clip's start.
    pub(super) events: Vec<ClipEvent>,
}

/// Keeps a window around every kill and cuts the idle between them; the kept
/// packets are re-stamped straight, so the clip plays through without jumps.
/// `pre` and `tail` are the seconds kept before and after every kill (the
/// settings); `post_tail` widens the last kill's window to the post-buffer.
/// `offset` maps unix seconds to the capture clock the buffer uses. The
/// moments in `events` that land in a kept window are stamped into the clip at
/// the same place their footage lands; the idle that was cut carries none.
pub(super) fn trim_idle(parts: Vec<FootagePart>, kills: &[i64], events: &[(EventKind, i64)], pre: i64, tail: i64, post_tail: u32, offset: i64) -> Vec<TrimmedPart> {
    if kills.is_empty() || parts.is_empty() {
        return parts.into_iter().map(|part| TrimmedPart { part, events: Vec::new() }).collect();
    }
    // The packets are Arc-backed, so keeping the original around for the
    // fallback is cheap.
    let fallback = parts.clone();
    let mut out = Vec::new();
    for part in parts {
        // The capture clock of each kill, in this part's own time.
        let mut keeps: Vec<(i64, i64)> = Vec::new();
        for &k in kills {
            let at = part.gaps.squeeze(k * 10_000_000 + offset);
            if at >= part.start_100ns && at < part.end_100ns {
                keeps.push((at - pre * 10_000_000, at + tail * 10_000_000));
            }
        }
        if let Some(last) = kills.last() {
            let at = part.gaps.squeeze(last * 10_000_000 + offset);
            if at >= part.start_100ns && at < part.end_100ns {
                keeps.push((at, at + i64::from(post_tail) * 10_000_000));
            }
        }
        keeps.sort();
        let mut merged: Vec<(i64, i64)> = Vec::new();
        for (a, b) in keeps {
            if let Some(top) = merged.last_mut() {
                if a <= top.1 {
                    top.1 = top.1.max(b);
                    continue;
                }
            }
            merged.push((a, b));
        }
        // How much idle is cut before each kept window starts. cum[k] is the
        // same amount the packets of window k lose, so a moment inside the
        // window stamps exactly where its footage lands.
        let mut cum: Vec<i64> = Vec::with_capacity(merged.len());
        let mut idle = 0_i64;
        let mut window_start = part.start_100ns;
        for (a, b) in &merged {
            idle += a - window_start;
            cum.push(idle);
            window_start = *b;
        }
        // Packets outside a kept window go; the rest slide straight together.
        // The idle before each keep is counted once, when the first packet of
        // that keep arrives.
        let mut removed = 0_i64;
        let mut prev_end = part.start_100ns;
        let mut keep = 0_usize;
        let mut counted = false;
        let mut kept: Vec<EncodedPacket> = Vec::new();
        for p in part.packets {
            while keep < merged.len() && merged[keep].1 <= p.pts_100ns {
                prev_end = merged[keep].1;
                keep += 1;
                counted = false;
            }
            if keep < merged.len() && p.pts_100ns >= merged[keep].0 {
                if !counted {
                    removed += merged[keep].0 - prev_end;
                    counted = true;
                }
                let mut q = p;
                q.pts_100ns -= removed;
                q.dts_100ns -= removed;
                kept.push(q);
            }
        }
        if kept.is_empty() {
            continue;
        }
        let start = kept[0].pts_100ns;
        let last = kept.last().unwrap();
        let end = last.pts_100ns + last.duration_100ns;
        let end_ms = (end - start) / 10_000;
        // The moments that land in a kept window stamp into the clip. Their
        // clock goes through the same squeeze as the kills, and their time in
        // the clip counts from where the kept footage starts: the part begins
        // at its own capture time, not at zero.
        let mut stamped: Vec<ClipEvent> = Vec::new();
        for &(kind, at) in events {
            let clock = part.gaps.squeeze(at * 10_000_000 + offset);
            if let Some(k) = merged.iter().position(|&(a, b)| a <= clock && clock < b) {
                let ms = (clock - cum[k] - start) / 10_000;
                if (0..=end_ms).contains(&ms) {
                    stamped.push(ClipEvent::new(kind, ms as u32));
                }
            }
        }
        stamped.sort_by_key(|e| e.at_ms);
        out.push(TrimmedPart {
            part: FootagePart {
                format: part.format,
                packets: kept,
                gaps: Gaps::default(),
                start_100ns: start,
                end_100ns: end,
            },
            events: stamped,
        });
    }
    if out.is_empty() {
        // None of the kills was in the buffer: keep everything.
        return fallback.into_iter().map(|part| TrimmedPart { part, events: Vec::new() }).collect();
    }
    out
}

/// "Valorant 2026-12-20 14-32-05.mp4" in `dir`, with " (2)" when there is
/// one already. Also what makes the clip's made-up title unique.
fn unique_clip_path(dir: &Path, safe_game: &str, tag: &str, ext: &str, now: i64) -> (PathBuf, u32, u64) {
    /// Handed out lately; those files may not exist yet.
    static TAKEN: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());
    let ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_millis())
        .unwrap_or(0);
    let seq = SPOOL_SEQ.fetch_add(1, Ordering::Relaxed);
    let when = match rewarp::win_ffi::local_datetime_parts(now) {
        Some((y, mo, d, h, mi, s)) => format!("{y:04}-{mo:02}-{d:02} {h:02}-{mi:02}-{s:02}"),
        None => format!("{now}_{ms:03}_{seq}"),
    };
    let mut taken = TAKEN.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let path = (1..)
        .map(|n| dir.join(if n == 1 { format!("{safe_game}{tag} {when}.{ext}") } else { format!("{safe_game}{tag} {when} ({n}).{ext}") }))
        .find(|p| !p.exists() && !taken.contains(p))
        .unwrap_or_else(|| dir.join(format!("{safe_game}_{now}_{ms:03}_{seq}.{ext}")));
    if taken.len() >= 32 {
        taken.remove(0);
    }
    taken.push(path.clone());
    (path, ms, seq)
}

fn check_free_space_for_save(folder: &Path, required_bytes: u64) -> Result<(), String> {
    const RESERVE_BYTES: u64 = 500 * 1024 * 1024;
    // The game's own folder may not exist yet.
    let existing = folder.ancestors().find(|p| p.exists()).unwrap_or(folder);
    if let Some(avail) = rewarp::library::free_disk_space_bytes(existing) {
        let needed = required_bytes.saturating_add(RESERVE_BYTES);
        if avail < needed {
            return Err(format!(
                "Low disk space: {} MB free, need {} MB (incl. 500 MB reserve)",
                avail / (1024 * 1024),
                needed / (1024 * 1024)
            ));
        }
    }
    Ok(())
}

fn finalize_to_library(core: &Arc<Mutex<DaemonCore>>, part: &FootagePart, info: &ClipInfo<'_>) -> Result<(), String> {
    let video_bytes: u64 =
        part.packets.iter().filter(|p| p.track == PacketTrack::Video).map(|p| p.data.len() as u64).sum();
    if let Some(parent) = info.path.parent() {
        check_free_space_for_save(parent, video_bytes)?;
    }
    let StreamFormat { width, height, fps, codec } = part.format;
    mux_packets_to_file(info.path, &part.packets, width, height, fps, codec, info.container, info.separate_audio)?;
    let duration = probe_mp4_metadata(info.path).map_or(part.secs() as f32, |m| m.duration_secs).max(0.5);

    let clips_root = match core.lock() {
        Ok(g) => PathBuf::from(&g.config.clips_folder),
        Err(_) => return Err("The recorder had a problem".to_owned()),
    };
    // Made here, not by the library: decoding takes too long for the lock.
    let thumb = rewarp::library::thumb_path_for(&clips_root, info.path);
    rewarp::library::ensure_thumbnail(info.path, &thumb, duration);

    let mut saved_id = None;
    let mut upload = None;
    if let Ok(mut g) = core.lock() {
        let codec = codec.short_name().to_owned();
        let meta = Mp4Metadata { duration_secs: duration, width, height, fps, codec, track_count: 0 };
        match g.library.register_clip(info.path, &clips_root, info.title, info.game, &meta, info.created_unix) {
            Ok(rec) => {
                let marks = bookmarks_in(part, &g.bookmarks, duration);
                if !marks.is_empty() {
                    let _ = g.library.set_bookmarks(rec.id, &marks);
                }
                // The timeline moments go in before the tag, so the clip file
                // carries them too.
                if !info.events.is_empty() {
                    let _ = g.library.set_events(rec.id, info.events);
                }
                g.tag(rec.id);
                saved_id = Some(rec.id);
            }
            Err(e) => {
                rewarp::log::error("daemon", &format!("register_clip failed for {}: {e}", info.path.display()));
                g.push_event(format!("Saved to {} but library DB failed: {e}", info.path.display()));
            }
        }
        upload = rewarp::fireshare::Target::from_config(&g.config);
        g.clips_dirty = true;
    }
    enforce_quota(core, saved_id);
    // The clip is saved; sending it to Fireshare can fail without undoing that.
    if let Some(target) = upload {
        let outcome = rewarp::fireshare::upload_clip(info.path, info.title, info.created_unix, &target);
        if let Ok(mut g) = core.lock() {
            match outcome {
                Ok(rewarp::fireshare::UploadOutcome::Uploaded) => {
                    rewarp::log::info("fireshare", &format!("uploaded {}", info.path.display()));
                    g.push_event(format!("Uploaded to Fireshare: {}", info.title));
                }
                Ok(rewarp::fireshare::UploadOutcome::AlreadyThere) => {
                    g.push_event(format!("Already on Fireshare: {}", info.title));
                }
                Err(e) => {
                    rewarp::log::warn("fireshare", &format!("upload failed: {e}"));
                    g.push_event(format!("Fireshare upload failed: {e}"));
                }
            }
        }
    }
    Ok(())
}

/// Bookmarks (ms) that fall in this clip.
fn bookmarks_in(part: &FootagePart, pressed: &VecDeque<(i64, i64)>, duration: f32) -> Vec<u32> {
    pressed
        .iter()
        .map(|&(at, lead)| (part.gaps.squeeze(at) - part.start_100ns, lead))
        // Pressed in the first seconds: marks the very start.
        .filter(|(at, _)| *at >= 0)
        .map(|(at, lead)| (at - lead).max(0) / 10_000)
        .filter(|ms| *ms < (duration * 1000.0) as i64)
        .map(|ms| ms as u32)
        .collect()
}

/// Makes room when the clips take more than the limit. Walks the whole clips
/// folder, so on its own database connection instead of under the core lock.
pub(super) fn enforce_quota(core: &Arc<Mutex<DaemonCore>>, keep: Option<i64>) {
    let settings =
        core.lock().map(|g| (PathBuf::from(&g.config.clips_folder), g.config.max_storage_gb, g.config.auto_delete_oldest));
    let Ok((root, max_gb, auto)) = settings else { return };
    let max_bytes = u64::from(max_gb) * 1024 * 1024 * 1024;
    let res = ClipLibrary::open_own()
        .and_then(|lib| lib.enforce_quota(&root, max_bytes, auto, keep));
    if let Ok(mut g) = core.lock() {
        match res {
            Ok(0) => {}
            Ok(_) => g.clips_dirty = true,
            Err(e) => {
                rewarp::log::warn("daemon", &format!("enforce_quota failed: {e}"));
                g.push_event(format!("Storage quota cleanup failed: {e}"));
            }
        }
    }
}

/// Ends the running recording, if any. Hand the result to
/// [`spawn_finalize_recording`] once the core lock is free.
pub(super) fn stop_recording_locked(g: &mut DaemonCore) -> Option<RecordingSpooler> {
    let spooler = {
        let mut sink = g.packet_sink.lock().ok()?;
        let s = sink.recording_spooler.take()?;
        sink.recording_active.store(false, Ordering::Relaxed);
        sink.recording_started_at_secs.store(0, Ordering::Relaxed);
        s
    };
    let target = g.recording_target_name.take().unwrap_or_else(|| "Desktop".to_owned());
    if g.recording_forced_desktop {
        g.recording_forced_desktop = false;
        if g.manual_source.as_deref() == Some("Desktop") {
            g.manual_source = None;
        }
    }
    g.push_event(format!("Stopping recording ({target})..."));
    Some(spooler)
}

/// Ends a recording that cannot go on (disk full or gone) while what it has can
/// still be saved, instead of pretending to record.
pub(super) fn stop_failing_recording(core: &Arc<Mutex<DaemonCore>>) {
    let Ok(mut g) = core.lock() else { return };
    if !g.recording_active.load(Ordering::Relaxed) {
        return;
    }
    let trouble = g.packet_sink.lock().ok().and_then(|s| s.recording_spooler.as_ref().and_then(|r| r.trouble()));
    let Some(why) = trouble else { return };
    let Some(spooler) = stop_recording_locked(&mut g) else { return };
    g.push_event(format!("Recording stopped: {why}"));
    drop(g);
    rewarp::log::warn("recorder", &format!("recording stopped: {why}"));
    play(Chime::RecordStop);
    spawn_finalize_recording(core, spooler);
}

pub(super) fn spawn_finalize_recording(core: &Arc<Mutex<DaemonCore>>, spooler: RecordingSpooler) {
    let core_bg = core.clone();
    let handle = thread::spawn(move || {
        let now = unix_now_secs();
        let res = save_spool(&core_bg, &spooler.finish(), now, |target, stamp| format!("{target} Recording {stamp}"));
        if let Ok(mut g) = core_bg.lock() {
            match res {
                Ok(Some(title)) => {
                    g.clip_flash_counter += 1;
                    g.push_event(format!("Recording saved: {title}"));
                }
                Ok(None) => g.push_event(rewarp::recorder::RECORDING_TOO_SHORT_MSG),
                Err(e) => g.push_event(format!("Recording failed: {e}. It is kept, and saved when ZECapturator starts next")),
            }
        }
    });
    if let Ok(mut g) = core.lock() {
        g.pending_finalizers.retain(|h| !h.is_finished());
        g.pending_finalizers.push(handle);
    }
}

/// Writes a recording's clips, then removes its spool; when that fails the
/// spool stays for the next start. Returns the title, or `None` if there was
/// nothing worth saving.
fn save_spool(
    core: &Arc<Mutex<DaemonCore>>,
    spool: &Path,
    created_unix: i64,
    title: impl Fn(&str, &str) -> String,
) -> Result<Option<String>, String> {
    let mut meta: SpoolMeta = read_spool_meta(spool).ok_or("the recording's details are missing")?;
    let folder = spool.parent().unwrap_or(Path::new(".")).to_path_buf();
    let parts = read_spool_parts(spool, &meta)?;
    let safe_game = rewarp::library::sanitize_filename(&meta.target);
    let mut first_title = None;
    let playable = parts.iter().filter(|p| check_recording_packets(&p.packets) == RecordingCheck::Ok);
    for (i, part) in playable.enumerate() {
        // Saved before something went wrong with a later part.
        if i < meta.parts_saved {
            continue;
        }
        let dir = folder.join(&safe_game);
        let (path, ms, seq) = unique_clip_path(&dir, &safe_game, " Recording", meta.container.ext(), created_unix);
        let name = title(&meta.target, &format!("{created_unix}_{ms:03}_{seq}"));
        let info = ClipInfo {
            path: &path,
            title: &name,
            game: &meta.target,
            container: meta.container,
            separate_audio: meta.separate_audio,
            created_unix,
            events: &[],
        };
        finalize_to_library(core, part, &info)?;
        meta.parts_saved = i + 1;
        update_spool_meta(spool, &meta);
        first_title.get_or_insert(name);
    }
    drop(parts);
    remove_spool(spool);
    Ok(first_title)
}

/// Turns recordings that were cut off by a crash (Rewarp, Windows or a power
/// cut), or could not be saved, into normal clips. Runs once, off every lock,
/// at start-up; `spools` were there before this run could record anything.
pub(super) fn recover_interrupted_recordings(core: &Arc<Mutex<DaemonCore>>, spools: Vec<PathBuf>) {
    if let Ok(root) = core.lock().map(|g| PathBuf::from(&g.config.clips_folder)) {
        rewarp::library::remove_unfinished_files(&root);
    }
    for spool in spools {
        let Some(meta) = read_spool_meta(&spool) else { continue };
        rewarp::log::info("recorder", &format!("recovering interrupted recording {}", spool.display()));
        match save_spool(core, &spool, meta.started_unix, |_, _| "Recovered recording".to_owned()) {
            Ok(Some(_)) => {
                if let Ok(mut g) = core.lock() {
                    g.push_event("Recovered a recording that was interrupted".to_owned());
                }
            }
            Ok(None) => {}
            // Kept for a later try (for example, the disk was full).
            Err(e) => rewarp::log::warn("recorder", &format!("recovery failed, will retry next start: {e}")),
        }
    }
}

/// Keeps "Start with Windows" working: checks the scheduled task now and then
/// and repairs it, and tries again sooner after a failure.
pub(super) fn keep_startup_task(core: &Arc<Mutex<DaemonCore>>, stop: &AtomicBool) {
    const CHECK_EVERY: u64 = 30 * 60;
    const RETRY_AFTER: u64 = 60;
    let Ok(exe) = std::env::current_exe() else { return };
    let mut first = true;
    let mut retry = RETRY_AFTER;
    while !stop.load(Ordering::Acquire) {
        let Ok(on) = core.lock().map(|g| g.config.start_with_windows) else { return };
        let mut wait = CHECK_EVERY;
        // "Off" is only enforced at the start: after that, the switch does it.
        if on || first {
            match set_start_with_windows(on, &exe) {
                Ok(()) => retry = RETRY_AFTER,
                Err(e) => {
                    rewarp::log::warn("startup", &format!("{e}; trying again in {retry} s"));
                    wait = retry;
                    retry = (retry * 2).min(CHECK_EVERY);
                }
            }
        }
        first = false;
        for _ in 0..wait * 4 {
            if stop.load(Ordering::Acquire) {
                return;
            }
            thread::sleep(Duration::from_millis(250));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rewarp::ring_buffer::PacketData;

    fn packet(pts: i64) -> EncodedPacket {
        EncodedPacket {
            track: PacketTrack::Video,
            pts_100ns: pts,
            dts_100ns: pts,
            duration_100ns: 10_000_000,
            is_idr_keyframe: pts == 0,
            data: PacketData::Memory(Arc::from(vec![0_u8])),
        }
    }

    #[test]
    fn idle_between_kills_is_cut_and_joined() {
        let part = FootagePart {
            format: StreamFormat { width: 1280, height: 720, fps: 100, codec: VideoCodec::Hevc },
            packets: (0..300).map(|i| packet(i * 10_000_000)).collect(),
            gaps: Gaps::default(),
            start_100ns: 0,
            end_100ns: 300 * 10_000_000,
        };
        // Kills are unix seconds; the part spans 300 s at one-second steps.
        let kills = [10, 200];
        let out = trim_idle(vec![part], &kills, &[], 5, 3, 5, 0);
        assert_eq!(out.len(), 1);
        let pts: Vec<i64> = out[0].part.packets.iter().map(|p| p.pts_100ns).collect();
        // Two windows — 5..13 s and 195..205 s (the post tail widens the
        // second one) — joined straight from zero.
        assert_eq!(pts.len(), 18);
        assert_eq!(pts[0], 0);
        assert!(pts.windows(2).all(|w| w[1] - w[0] == 10_000_000));
    }

    #[test]
    fn no_kills_keeps_everything() {
        let part = FootagePart {
            format: StreamFormat { width: 1280, height: 720, fps: 100, codec: VideoCodec::Hevc },
            packets: (0..50).map(|i| packet(i * 10_000_000)).collect(),
            gaps: Gaps::default(),
            start_100ns: 0,
            end_100ns: 50 * 10_000_000,
        };
        let out = trim_idle(vec![part], &[], &[], 5, 3, 5, 0);
        assert_eq!(out[0].part.packets.len(), 50);
        assert!(out[0].events.is_empty());
    }

    #[test]
    fn moments_stamp_where_their_footage_lands() {
        let part = FootagePart {
            format: StreamFormat { width: 1280, height: 720, fps: 100, codec: VideoCodec::Hevc },
            packets: (0..300).map(|i| packet(i * 10_000_000)).collect(),
            gaps: Gaps::default(),
            start_100ns: 0,
            end_100ns: 300 * 10_000_000,
        };
        // The kept windows are 5..13 s and 195..205 s; 5 s and 187 s of idle
        // are cut before them.
        let kills = [10, 200];
        let events = [
            (EventKind::Kill, 11),
            (EventKind::Death, 200),
            // In the idle that was cut: stamps nowhere.
            (EventKind::Flash, 100),
            (EventKind::Flash, 12),
        ];
        let out = trim_idle(vec![part], &kills, &events, 5, 3, 5, 0);
        assert_eq!(out.len(), 1);
        // The kill at 11 s sits 6 s into the clip; the flash at 12 s, 7 s.
        // The death at 200 s sits 8 s (first window) + 5 s into the second.
        let stamped: Vec<(&str, u32)> = out[0].events.iter().map(|e| (e.kind.as_str(), e.at_ms)).collect();
        assert_eq!(stamped, vec![("kill", 6_000), ("flash", 7_000), ("death", 13_000)]);
    }

    #[test]
    fn moments_stamp_right_after_a_pause_too() {
        let mut gaps = Gaps::default();
        // The part starts at an absolute capture time, not at zero, and holds a
        // four-second pause: the video goes on at 1000 s having skipped four.
        let base = 900 * 10_000_000;
        gaps.add(base + 100 * 10_000_000, 4 * 10_000_000);
        let part = FootagePart {
            format: StreamFormat { width: 1280, height: 720, fps: 100, codec: VideoCodec::Hevc },
            packets: (0..300).map(|i| packet(base + i * 10_000_000)).collect(),
            gaps,
            start_100ns: base,
            end_100ns: base + 300 * 10_000_000,
        };
        // The kill at 998 s is before the pause; the one at 1050 s is after it,
        // so its footage sits four seconds earlier than its clock says.
        let kills = [998, 1050];
        let events = [
            (EventKind::Flash, 994),
            (EventKind::Kill, 998),
            (EventKind::Death, 1050),
            // Past the pause and past the last window: stamps nowhere.
            (EventKind::Flash, 1020),
        ];
        let out = trim_idle(vec![part], &kills, &events, 5, 3, 5, 0);
        assert_eq!(out.len(), 1);
        let stamped: Vec<(&str, u32)> = out[0].events.iter().map(|e| (e.kind.as_str(), e.at_ms)).collect();
        // The death lands where its footage lands (1046 s squeezed, 133 s of
        // idle and 900 s of part before it), not where its raw clock says.
        assert_eq!(stamped, vec![("flash", 1_000), ("kill", 5_000), ("death", 13_000)]);
    }
}
