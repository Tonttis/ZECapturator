//! The list of clips: an SQLite file next to the settings.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use rusqlite::{params, Connection, Params};
use serde::{Deserialize, Serialize};

use crate::player::extract_mp4_thumbnail_jpg;
use crate::remuxer::{probe_mp4_metadata, Mp4Metadata};
use crate::win_ffi::unix_now_secs;

mod disk;
mod files;
mod import;
mod names;
mod sync;
mod trash;

pub use import::*;
pub use disk::*;
pub use names::*;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ClipRecord {
    pub id: i64,
    pub file_path: String,
    pub thumb_path: String,
    pub title: String,
    pub game: String,
    pub duration_secs: f32,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub codec: String,
    pub size_bytes: u64,
    pub created_at_unix: i64,
    pub favorite: bool,
    pub collection: Option<String>,
    /// Bookmarked moments, in milliseconds from the start.
    #[serde(default)]
    pub bookmarks_ms: Vec<u32>,
    /// What happened in the clip — kills, deaths, flashes — with the moment
    /// each one landed at, in milliseconds from the start.
    #[serde(default)]
    pub events: Vec<crate::clip_event::ClipEvent>,
}

impl ClipRecord {
    /// "1080p". A vertical clip goes by its short side, like everywhere else.
    pub fn resolution_badge(&self) -> String {
        let (long, short) = if self.width < self.height { (self.height, self.width) } else { (self.width, self.height) };
        if short >= 2160 || long >= 3840 {
            "4K".to_owned()
        } else if short >= 1440 {
            "1440p".to_owned()
        } else if short >= 1080 {
            "1080p".to_owned()
        } else if short > 0 {
            format!("{short}p")
        } else {
            "unknown".to_owned()
        }
    }

    pub fn duration_str(&self) -> String {
        let total = self.duration_secs.round().max(0.0) as u32;
        format!("{}:{:02}", total / 60, total % 60)
    }

    pub fn relative_time(&self, now_unix: i64) -> String {
        let delta = (now_unix - self.created_at_unix).max(0);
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

/// Everything in a [`ClipRecord`], in the order `row_to_clip` reads it.
const COLUMNS: &str = "id, file_path, thumb_path, title, game, duration_secs, width, height, fps, codec,
    size_bytes, created_at_unix, favorite, collection, bookmarks, events";

const SCHEMA: &str = "PRAGMA journal_mode = WAL;
    PRAGMA busy_timeout = 5000;
    CREATE TABLE IF NOT EXISTS clips (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        file_path TEXT NOT NULL UNIQUE,
        thumb_path TEXT NOT NULL DEFAULT '',
        title TEXT NOT NULL,
        game TEXT NOT NULL,
        duration_secs REAL NOT NULL,
        width INTEGER NOT NULL,
        height INTEGER NOT NULL,
        fps INTEGER NOT NULL,
        codec TEXT NOT NULL,
        size_bytes INTEGER NOT NULL,
        created_at_unix INTEGER NOT NULL,
        favorite INTEGER NOT NULL DEFAULT 0,
        collection TEXT,
        deleted_at_unix INTEGER
    );
    CREATE INDEX IF NOT EXISTS idx_clips_active_created
        ON clips(deleted_at_unix, created_at_unix DESC, id DESC);
    CREATE INDEX IF NOT EXISTS idx_clips_prune
        ON clips(deleted_at_unix, favorite, created_at_unix ASC, id ASC);";

pub struct ClipLibrary {
    conn: Connection,
}

impl ClipLibrary {
    pub fn open(db_path: &Path) -> Result<Self, String> {
        if let Some(parent) = db_path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("create db dir: {e}"))?;
        }
        let conn = Connection::open(db_path).map_err(|e| format!("open sqlite: {e}"))?;
        conn.execute_batch(SCHEMA).map_err(|e| format!("init schema: {e}"))?;
        // Added later; fails harmlessly when the column is already there.
        let _ = conn.execute("ALTER TABLE clips ADD COLUMN bookmarks TEXT", []);
        let _ = conn.execute("ALTER TABLE clips ADD COLUMN events TEXT", []);
        Ok(Self { conn })
    }

    /// The library of this PC, on a connection of its own: for long work that
    /// must not hold the recorder's lock.
    pub fn open_own() -> Result<Self, String> {
        Self::open(&crate::config::AppConfig::app_data_dir().join("clips.db"))
    }

    /// The clips a `WHERE`/`ORDER BY` picks.
    fn clips(&self, which: &str, args: impl Params) -> Result<Vec<ClipRecord>, String> {
        let text = |e: rusqlite::Error| e.to_string();
        let mut query = self.conn.prepare_cached(&format!("SELECT {COLUMNS} FROM clips {which}")).map_err(text)?;
        let rows = query.query_map(args, row_to_clip).map_err(text)?;
        Ok(rows.flatten().collect())
    }

    /// Runs one change.
    fn change(&self, sql: &str, args: impl Params) -> Result<(), String> {
        self.conn.prepare_cached(sql).and_then(|mut s| s.execute(args)).map(|_| ()).map_err(|e| e.to_string())
    }

    pub fn list_active_clips(&self) -> Result<Vec<ClipRecord>, String> {
        self.clips("WHERE deleted_at_unix IS NULL ORDER BY created_at_unix DESC, id DESC", [])
    }

    pub fn get_by_id(&self, id: i64) -> Result<Option<ClipRecord>, String> {
        Ok(self.clips("WHERE id = ?1", [id])?.pop())
    }

    fn get_by_path(&self, file: &str) -> Result<Option<ClipRecord>, String> {
        Ok(self.clips("WHERE file_path = ?1", [file])?.pop())
    }

    fn clip(&self, id: i64) -> Result<ClipRecord, String> {
        self.get_by_id(id)?.ok_or_else(|| "Clip not found".to_owned())
    }

    /// Enters a clip, or brings the one with this file up to date.
    pub fn register_clip(
        &self,
        file: &Path,
        clips_root: &Path,
        title: &str,
        game: &str,
        meta: &Mp4Metadata,
        created_at_unix: i64,
    ) -> Result<ClipRecord, String> {
        let size = fs::metadata(file).map_or(0, |m| m.len());
        let picture = thumb_path_for(clips_root, file);
        ensure_thumbnail(file, &picture, meta.duration_secs);
        let picture = if picture.exists() { picture.to_string_lossy() } else { "".into() };
        let path = file.to_string_lossy();
        self.change(
            "INSERT INTO clips (file_path, thumb_path, title, game, duration_secs, width, height, fps, codec,
                                size_bytes, created_at_unix)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
             ON CONFLICT(file_path) DO UPDATE SET
                 thumb_path = excluded.thumb_path, title = excluded.title, game = excluded.game,
                 duration_secs = excluded.duration_secs, width = excluded.width, height = excluded.height,
                 fps = excluded.fps, codec = excluded.codec, size_bytes = excluded.size_bytes,
                 created_at_unix = excluded.created_at_unix, deleted_at_unix = NULL",
            params![
                path, picture, title, game, meta.duration_secs, meta.width, meta.height, meta.fps, meta.codec,
                size as i64, created_at_unix,
            ],
        )
        .map_err(|e| format!("insert clip: {e}"))?;
        self.get_by_path(&path)?.ok_or_else(|| "Failed to retrieve inserted clip".to_owned())
    }

    pub fn toggle_favorite(&self, id: i64) -> Result<bool, String> {
        self.change("UPDATE clips SET favorite = (favorite = 0) WHERE id = ?1", [id])?;
        Ok(self.clip(id)?.favorite)
    }

    /// Records what is in a clip's file now.
    pub fn update_clip_after_edit(&self, id: i64, meta: &Mp4Metadata, size_bytes: u64) -> Result<(), String> {
        self.change(
            "UPDATE clips SET duration_secs = ?1, width = ?2, height = ?3, fps = ?4, codec = ?5, size_bytes = ?6
             WHERE id = ?7",
            params![meta.duration_secs, meta.width, meta.height, meta.fps, meta.codec, size_bytes as i64, id],
        )
    }

    /// Records that a clip is in another file now, with its picture.
    pub fn replace_file(&self, id: i64, file: &Path, picture: &Path) -> Result<(), String> {
        self.change(
            "UPDATE clips SET file_path = ?1, thumb_path = ?2 WHERE id = ?3",
            params![file.to_string_lossy(), picture.to_string_lossy(), id],
        )
    }

    /// Replaces a clip's bookmarks.
    pub fn set_bookmarks(&self, id: i64, marks_ms: &[u32]) -> Result<(), String> {
        let text = marks_ms.iter().map(u32::to_string).collect::<Vec<_>>().join(",");
        self.change("UPDATE clips SET bookmarks = ?1 WHERE id = ?2", params![text, id])
    }

    /// Replaces a clip's timeline events.
    pub fn set_events(&self, id: i64, events: &[crate::clip_event::ClipEvent]) -> Result<(), String> {
        self.change("UPDATE clips SET events = ?1 WHERE id = ?2", params![crate::clip_event::to_text(events), id])
    }

    fn forget(&self, id: i64) -> Result<(), String> {
        self.change("DELETE FROM clips WHERE id = ?1", [id])
    }
}

/// Bookmarks are stored as "1200,8400" (milliseconds).
fn parse_bookmarks(s: &str) -> Vec<u32> {
    s.split(',').filter_map(|n| n.trim().parse().ok()).collect()
}

fn row_to_clip(r: &rusqlite::Row<'_>) -> rusqlite::Result<ClipRecord> {
    // A damaged entry shows as "unknown" instead of as nonsense.
    let number = |column: usize, real: std::ops::RangeInclusive<i64>| -> rusqlite::Result<u32> {
        let n: i64 = r.get(column)?;
        Ok(if real.contains(&n) { n as u32 } else { 0 })
    };
    Ok(ClipRecord {
        id: r.get(0)?,
        file_path: r.get(1)?,
        thumb_path: r.get(2)?,
        title: r.get(3)?,
        game: r.get(4)?,
        duration_secs: r.get(5)?,
        width: number(6, 16..=16384)?,
        height: number(7, 16..=16384)?,
        fps: number(8, 1..=480)?,
        codec: r.get(9)?,
        size_bytes: u64::try_from(r.get::<_, i64>(10)?).unwrap_or(0),
        created_at_unix: r.get(11)?,
        favorite: r.get(12)?,
        collection: r.get(13)?,
        bookmarks_ms: parse_bookmarks(&r.get::<_, Option<String>>(14)?.unwrap_or_default()),
        events: crate::clip_event::parse(&r.get::<_, Option<String>>(15)?.unwrap_or_default()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::VideoCodec;
    use crate::ring_buffer::{EncodedPacket, PacketTrack};

    /// Only the order is checked: deleting would fill the real Recycle Bin.
    #[test]
    fn size_limit_empties_the_trash_before_it_takes_clips() {
        let base = crate::test_dir::TestDir::new("quota");
        let root = base.join("clips");
        fs::create_dir_all(&root).unwrap();
        let lib = ClipLibrary::open(&base.join("clips.db")).unwrap();
        let add = |name: &str, created: i64| {
            let p = root.join(name);
            fs::write(&p, vec![0_u8; 1000]).unwrap();
            lib.register_clip(&p, &root, name, "G", &Mp4Metadata { duration_secs: 1.0, width: 1, height: 1, fps: 30, codec: "H.264".into(), track_count: 1 }, created).unwrap().id
        };
        let (fav, old, trashed, new) = (add("a.mkv", 1), add("b.mkv", 2), add("c.mkv", 3), add("d.mkv", 4));
        lib.toggle_favorite(fav).unwrap();
        lib.soft_delete_clip(trashed, 10).unwrap();
        let order: Vec<i64> = lib.quota_candidates().unwrap().iter().map(|c| c.id).collect();
        assert_eq!(order, [trashed, old, new]);
    }

    #[test]
    fn events_survive_the_database() {
        let base = crate::test_dir::TestDir::new("events");
        let root = base.join("clips");
        fs::create_dir_all(&root).unwrap();
        let lib = ClipLibrary::open(&base.join("clips.db")).unwrap();
        let p = root.join("a.mkv");
        fs::write(&p, vec![0_u8; 100]).unwrap();
        let rec = lib
            .register_clip(&p, &root, "Ace", "G", &Mp4Metadata { duration_secs: 1.0, width: 1, height: 1, fps: 30, codec: "H.264".into(), track_count: 1 }, 1)
            .unwrap();
        assert!(rec.events.is_empty());
        let events = vec![
            crate::clip_event::ClipEvent::new(crate::clip_event::EventKind::Kill, 1_200),
            crate::clip_event::ClipEvent::new(crate::clip_event::EventKind::Death, 9_000),
        ];
        lib.set_events(rec.id, &events).unwrap();
        // A fresh connection reads them back, and a damaged entry stays empty.
        let reopened = ClipLibrary::open(&base.join("clips.db")).unwrap();
        assert_eq!(reopened.get_by_id(rec.id).unwrap().unwrap().events, events);
        lib.change("UPDATE clips SET events = ?1 WHERE id = ?2", params!["broken{", rec.id]).unwrap();
        assert!(reopened.get_by_id(rec.id).unwrap().unwrap().events.is_empty());
    }

    #[test]
    fn corrupt_mp4_warns_once_mkv_not_unknown_and_import_dedups() {
        let base = crate::test_dir::TestDir::new("library");
        let clips_root = base.join("clips");
        let src_dir = base.join("import_src");
        fs::create_dir_all(&clips_root).expect("mkdir clips");
        fs::create_dir_all(&src_dir).expect("mkdir src");
        let lib = ClipLibrary::open(&base.join("clips.db")).expect("open db");

        let corrupt_mp4 = clips_root.join("corrupt.mp4");
        fs::write(&corrupt_mp4, b"not a valid mp4").expect("write corrupt");
        let mkv = clips_root.join("sample.mkv");
        fs::write(&mkv, b"dummy mkv").expect("write mkv");

        lib.sync_folder(&clips_root).expect("first sync");
        lib.sync_folder(&clips_root).expect("second sync");

        let mkv_rec = lib
            .get_by_path(&mkv.to_string_lossy())
            .expect("get mkv")
            .expect("mkv registered");
        assert_eq!(mkv_rec.codec, "MKV");

        let valid_mp4 = src_dir.join("valid.mp4");
        let pkt = EncodedPacket {
            track: PacketTrack::Video,
            pts_100ns: 0,
            dts_100ns: 0,
            duration_100ns: 166_667,
            is_idr_keyframe: true,
            data: vec![0x00, 0x00, 0x00, 0x01, 0x67, 0x42, 0x00, 0x1E, 0x00, 0x00, 0x00, 0x01, 0x68, 0xCE, 0x3C, 0x80, 0x00, 0x00, 0x00, 0x01, 0x65, 0x88, 0x84].into(),
        };
        crate::remuxer::mux_packets_to_mp4(&valid_mp4, &[pkt], 1280, 720, 60, VideoCodec::H264, false)
            .expect("mux valid mp4");

        let (imp1, skip1) = import_external_clips(std::slice::from_ref(&src_dir), &clips_root, false).expect("import 1");
        assert_eq!(imp1, 1);
        assert_eq!(skip1, 0);
        let (imp2, skip2) = import_external_clips(&[src_dir], &clips_root, false).expect("import 2");
        assert_eq!(imp2, 0);
        assert_eq!(skip2, 1);

        lib.sync_folder(&clips_root).expect("sync after import");
        let imported_mp4 = clips_root.join("import_src").join("valid.mp4");
        let valid_rec = lib
            .get_by_path(&imported_mp4.to_string_lossy())
            .expect("get valid")
            .expect("valid registered");
        assert_eq!(valid_rec.width, 1280);
        assert_eq!(valid_rec.codec, "H.264");

        let heal_mp4 = clips_root.join("heal_me.mp4");
        fs::copy(&valid_mp4, &heal_mp4).expect("copy heal mp4");
        let broken = lib
            .register_clip(&heal_mp4, &clips_root, "Heal", "Test", &Mp4Metadata { duration_secs: 0.0, width: 0, height: 0, fps: 0, codec: "UNKNOWN".into(), track_count: 1 }, 100)
            .expect("register broken");
        assert_eq!(broken.codec, "UNKNOWN");
        lib.sync_folder(&clips_root).expect("sync heal");
        let healed = lib
            .get_by_id(broken.id)
            .expect("get healed")
            .expect("healed exists");
        assert_eq!(healed.width, 1280);
        assert_eq!(healed.codec, "H.264");
        assert!(healed.duration_secs > 0.0);
    }
}

#[cfg(test)]
mod real_file_tests {
    use super::*;

    #[test]
    fn real_file_names_and_folders() {
        let stem = real_file_stem("I'm the  best", 1_797_600_000);
        assert!(stem.starts_with("I'm-the-best_20"), "{stem}");
        assert_eq!(stem.matches('_').count(), 2, "{stem}");
        assert_eq!(real_file_stem("a/b:c", 0).split('_').next(), Some("a"));
        let root = Path::new("C:/Clips");
        assert_eq!(folder_dir(root, Some("Aces/Best"), "Valorant"), root.join("Aces").join("Best"));
        assert_eq!(folder_dir(root, None, "Valorant"), root.join("Valorant"));
        assert_eq!(folder_dir(root, None, ""), root.join("Desktop"));
    }
}
