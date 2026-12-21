//! In-game triggers on the recorder side: a small listener that reads the
//! game's Game State pushes, and the queue that turns hits into clips. Kills
//! that land close together become one clip ("Kill", "2K", "3K", "4K", "Ace");
//! kills of one CS2 round become one clip that waits for the round to end.
//! The wait between clips keeps it from spamming. Nothing here touches the
//! game — it only listens and saves.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicI64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use rewarp::clip_event::EventKind;
use rewarp::triggers::engine::{Hit, HitKind, TimedEvent};
use rewarp::triggers::gsi;
use rewarp::triggers::{multikill_name, now_unix, GSI_PORT};

use super::*;

/// Reads Game State pushes on localhost until the recorder stops. A push that
/// cannot be read is answered and dropped; the game is never told to stop.
pub(super) fn run_gsi_listener(core: &Arc<Mutex<DaemonCore>>, stop: &Arc<AtomicBool>) {
    let listener = match TcpListener::bind(("127.0.0.1", GSI_PORT)) {
        Ok(l) => l,
        Err(e) => {
            rewarp::log::warn("triggers", &format!("Game State listener could not use port {GSI_PORT}: {e}"));
            return;
        }
    };
    listener.set_nonblocking(true).ok();
    rewarp::log::info("triggers", &format!("Game State listener waiting on port {GSI_PORT}"));
    while !stop.load(Ordering::Acquire) {
        match listener.accept() {
            Ok((stream, _)) => handle_connection(core, stream),
            Err(_) => thread::sleep(Duration::from_millis(50)),
        }
    }
}

fn handle_connection(core: &Arc<Mutex<DaemonCore>>, mut stream: std::net::TcpStream) {
    stream.set_read_timeout(Some(Duration::from_secs(5))).ok();
    stream.set_write_timeout(Some(Duration::from_secs(5))).ok();
    let mut buf = Vec::new();
    let mut chunk = [0_u8; 4096];
    // Headers first, up to the blank line.
    let header_end = loop {
        match stream.read(&mut chunk) {
            Ok(0) => return,
            Ok(n) => {
                buf.extend_from_slice(&chunk[..n]);
                if let Some(pos) = find_headers_end(&buf) {
                    break pos;
                }
                if buf.len() > 64 * 1024 {
                    return;
                }
            }
            Err(_) => return,
        }
    };
    let head = String::from_utf8_lossy(&buf[..header_end]).into_owned();
    let want = parse_content_length(&head).unwrap_or(0);
    // Then the body, up to what the header promised.
    while buf.len() < header_end + 4 + want {
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
            Err(_) => break,
        }
    }
    let body = &buf[header_end + 4..];
    let _ = respond(&mut stream);
    if let Ok(payload) = serde_json::from_slice::<gsi::Payload>(body) {
        observe_push(core, &payload);
    }
}

fn find_headers_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n")
}

fn parse_content_length(head: &str) -> Option<usize> {
    for line in head.lines() {
        let (name, value) = match line.split_once(':') {
            Some(pair) => pair,
            None => continue,
        };
        if name.trim().eq_ignore_ascii_case("content-length") {
            return value.trim().parse().ok();
        }
    }
    None
}

fn respond(stream: &mut std::net::TcpStream) -> std::io::Result<()> {
    stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}")
}

/// One push in: the engine decides, and what passes the gate becomes a clip.
fn observe_push(core: &Arc<Mutex<DaemonCore>>, payload: &gsi::Payload) {
    let (hits, events, round_done) = {
        let mut g = match core.lock() {
            Ok(g) => g,
            Err(_) => return,
        };
        let out = g.triggers.observe(payload);
        (out.hits, out.events, out.round_over || out.died || out.seeded)
    };
    remember_events(&events);
    // A kill can carry what the game state never reports: the picture tells a
    // no-scope, the kill-feed row tells wallbang, through smoke and jump-shot.
    if let Some(first) = events.iter().find(|e| e.kind.is_kill()) {
        let sniper = events.iter().any(|e| e.kind == EventKind::Sniper);
        spawn_special_check(first.at_unix, sniper);
    }
    if !hits.is_empty() {
        dispatch_hits(core, hits);
    }
    // The round went on, the player died, or the map changed: the kills of the
    // round are done, and their clip saves now instead of waiting.
    if round_done {
        flush_round_batches();
    }
}

/// Recent game moments for the clip's timeline, newest last: kind and unix
/// seconds. A clip saves only finds what the replay buffer still holds, so
/// anything older than the buffer falls out.
static TIMELINE: Mutex<VecDeque<(EventKind, i64)>> = Mutex::new(VecDeque::new());
/// How long moments are kept for stamping clips.
const TIMELINE_KEEP_SECS: i64 = 300;

/// Keeps the moments; anything older than the replay window falls out.
fn remember_events(events: &[TimedEvent]) {
    if events.is_empty() {
        return;
    }
    let now = now_unix();
    let mut t = TIMELINE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    for e in events {
        t.push_back((e.kind, e.at_unix));
    }
    while t.front().is_some_and(|(_, at)| now - *at > TIMELINE_KEEP_SECS) {
        t.pop_front();
    }
}

/// The moments kept so far, oldest first.
fn timeline_events() -> Vec<(EventKind, i64)> {
    let t = TIMELINE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    t.iter().copied().collect()
}

/// Converts a captured BGRA frame to the RGBA picture the readers use.
fn bgra_to_image(frame: &rewarp::screenshot::RawFrame) -> image::RgbaImage {
    let mut rgba = frame.bgra.clone();
    for px in rgba.chunks_exact_mut(4) {
        px.swap(0, 2);
    }
    image::RgbaImage::from_raw(frame.width, frame.height, rgba).unwrap_or_default()
}

/// Marks a moment on the timeline, keeping the replay window. A kind already
/// marked within the kill feed's lifetime is not marked twice: an old row still
/// on screen would otherwise repeat what an earlier kill already carries.
fn mark_special(kind: EventKind, at_unix: i64) {
    let now = now_unix();
    let mut t = TIMELINE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if t.iter().any(|&(k, at)| k == kind && (at - at_unix).abs() <= 8) {
        return;
    }
    t.push_back((kind, at_unix));
    while t.front().is_some_and(|(_, at)| now - *at > TIMELINE_KEEP_SECS) {
        t.pop_front();
    }
}

/// After a kill, read the next captured picture: the scope tells a no-scope,
/// the kill-feed row tells wallbang, through smoke and jump-shot. The picture
/// rides the capture loop's frame request — the one a screenshot uses — so
/// capture never stalls, and nothing is marked when the picture cannot be read.
fn spawn_special_check(at_unix: i64, sniper: bool) {
    thread::spawn(move || {
        // The kill feed shows its row a moment after the kill.
        thread::sleep(Duration::from_millis(200));
        let (tx, rx) = std::sync::mpsc::channel();
        {
            let mut slot = match super::screenshot::SCREENSHOT_PENDING.lock() {
                Ok(s) => s,
                Err(_) => return,
            };
            if slot.is_some() {
                return; // a screenshot already waits for this slot
            }
            *slot = Some(tx);
        }
        super::screenshot::SCREENSHOT_REQUESTED.store(true, Ordering::Release);
        let frame = rx.recv_timeout(Duration::from_millis(500)).ok();
        if let Ok(mut slot) = super::screenshot::SCREENSHOT_PENDING.lock() {
            slot.take();
        }
        let Some(frame) = frame else { return };
        let rgba = bgra_to_image(&frame);
        if rgba.width() == 0 || rgba.height() == 0 {
            return;
        }
        if sniper && !rewarp::killfeed::is_scoped(&rgba) {
            mark_special(EventKind::NoScope, at_unix);
        }
        for kind in rewarp::killfeed::special_kills(&rgba) {
            if kind == EventKind::NoScope && sniper {
                // The scope check has already said its word on this kill.
                continue;
            }
            mark_special(kind, at_unix);
        }
    });
}

/// Hits wait here until the action goes quiet, then save as one clip.
struct PendingBatch {
    game: String,
    kind: HitKind,
    what: String,
    count: usize,
    last_unix: i64,
    deadline: Instant,
    post: u32,
    /// The round of the game, when it said one; kills of one round join.
    round: Option<i32>,
    /// The map of the game, when it said one; it goes into the clip's name.
    map: Option<String>,
    /// The game mode, when it said one; it goes into the clip's name too.
    mode: Option<String>,
    /// When each kill of the batch happened, to trim the idle around them.
    kills: Vec<i64>,
}

impl PendingBatch {
    /// When the first kill of the batch happened.
    fn first_unix(&self) -> i64 {
        self.kills.first().copied().unwrap_or(self.last_unix)
    }
}

static QUEUE: Mutex<VecDeque<PendingBatch>> = Mutex::new(VecDeque::new());
/// Unix seconds when the last trigger clip began saving; the wait between
/// clips is measured from here.
static LAST_TRIGGER_CLIP: AtomicI64 = AtomicI64::new(0);
/// The round of the last trigger clip; the wait does not hold its kills.
static LAST_TRIGGER_ROUND: AtomicI32 = AtomicI32::new(i32::MIN);
/// Never let the queue grow without end when hits pile up.
const MAX_QUEUE: usize = 8;
/// Seconds between two kills of the same round that still join one clip.
const ROUND_GAP_SECS: i64 = 60;
/// One clip names at most an Ace; further kills start a new clip.
const MAX_COUNT: usize = 5;
/// A round clip waits for the round to end; this long it may not stay pending,
/// so its kills never fall out of the replay buffer (which keeps 240 s).
const AGE_CAP_SECS: i64 = 210;
/// The deadline of a round clip until the round ends: far ahead, so the round
/// signals and the limits above decide when it saves.
const ROUND_HOLD: Duration = Duration::from_secs(3600);

/// Puts hits into the queue: a kill that lands close to the last one joins it
/// (the clip becomes "2K", "3K"...), and a new clip only starts once the wait
/// between clips has passed. Never holds the core lock while it waits.
pub(super) fn dispatch_hits(core: &Arc<Mutex<DaemonCore>>, hits: Vec<Hit>) {
    let (post, cooldown) = match core.lock() {
        Ok(g) => (g.config.trigger_post_buffer_secs, i64::from(g.config.trigger_cooldown_secs)),
        Err(_) => return,
    };
    let now = now_unix();
    let last_clip = LAST_TRIGGER_CLIP.load(Ordering::Acquire);
    let last_round = LAST_TRIGGER_ROUND.load(Ordering::Acquire);
    let mut q = QUEUE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    for hit in hits {
        place_hit(&mut q, &hit, post, cooldown, last_clip, last_round, now);
    }
}

/// Where one hit goes: joined to a batch it belongs to, queued as a new one,
/// or held back by the wait between clips. A kill joins any kill batch of the
/// same round already waiting — a loud-mic clip between two kills must not split
/// the round into two clips. Kills are never held by the wait: the round merge
/// is what keeps them from spamming. `last_clip` is when the last clip began
/// saving; `now` is in unix seconds.
fn place_hit(q: &mut VecDeque<PendingBatch>, hit: &Hit, post: u32, cooldown: i64, last_clip: i64, last_round: i32, now: i64) {
    let joinable = |b: &PendingBatch| {
        b.game == hit.game
            && b.kind == hit.kind
            && b.what == hit.what
            && b.count < MAX_COUNT
            && (now - b.last_unix <= i64::from(post)
                || (b.round.is_some() && b.round == hit.round && now - b.last_unix <= ROUND_GAP_SECS))
    };
    if let Some(b) = q.iter_mut().rev().find(|b| joinable(b)) {
        // The action went on: one more of the same in the same clip.
        b.count += 1;
        b.last_unix = now;
        // A round clip does not go quiet on its own; joining does not bring its
        // deadline closer, the round decides.
        if b.round.is_none() {
            b.deadline = Instant::now() + Duration::from_secs(u64::from(post));
        }
        if hit.kind == HitKind::Kill {
            b.kills.push(now);
        }
        return;
    }
    let held = hit.kind != HitKind::Kill
        && now - last_clip < cooldown
        && !hit.round.is_some_and(|r| r == last_round);
    if held {
        rewarp::log::info("triggers", &format!("{} — {} — the wait between clips has not passed", hit.game, hit.what));
        return;
    }
    if q.len() >= MAX_QUEUE {
        q.pop_front();
    }
    let holds_round = hit.kind == HitKind::Kill && hit.round.is_some();
    q.push_back(PendingBatch {
        game: hit.game.clone(),
        kind: hit.kind,
        what: hit.what.clone(),
        count: 1,
        last_unix: now,
        deadline: if holds_round {
            Instant::now() + ROUND_HOLD
        } else {
            Instant::now() + Duration::from_secs(u64::from(post))
        },
        post,
        round: hit.round,
        map: hit.map.clone(),
        mode: hit.mode.clone(),
        kills: if hit.kind == HitKind::Kill { vec![now] } else { Vec::new() },
    });
}

/// The round ended or the player died: kill clips of that round are done and
/// save now, instead of waiting for their limits.
fn flush_round_batches() {
    let mut q = QUEUE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    for b in q.iter_mut() {
        if b.kind == HitKind::Kill && b.round.is_some() {
            b.deadline = Instant::now();
        }
    }
}

/// Saves queued trigger clips one at a time, each after the action has gone
/// quiet. One save at a time, so clips never collide. A round clip may wait
/// behind a death clip: any batch that is due saves, not only the first.
pub(super) fn run_trigger_queue(core: &Arc<Mutex<DaemonCore>>, stop: &Arc<AtomicBool>) {
    while !stop.load(Ordering::Acquire) {
        let due = {
            let mut q = QUEUE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            let (instant, unix) = (Instant::now(), now_unix());
            q.iter().position(|b| is_due(b, instant, unix)).and_then(|i| q.remove(i))
        };
        match due {
            Some(batch) => save_trigger_batch(core, &batch),
            None => thread::sleep(Duration::from_millis(100)),
        }
    }
}

/// Whether a batch may save now: its quiet deadline passed, or a round clip
/// waited long enough that the round must have gone on without a word.
fn is_due(b: &PendingBatch, instant: Instant, unix: i64) -> bool {
    if b.deadline <= instant {
        return true;
    }
    b.kind == HitKind::Kill
        && b.round.is_some()
        && (unix - b.last_unix > ROUND_GAP_SECS || unix - b.first_unix() > AGE_CAP_SECS)
}

/// The place a clip is named after: the map, with the game mode behind it when
/// the game said one — "de_mirage comp", "de_blitz wingman". Either alone, or
/// neither.
fn place_of(map: Option<&str>, mode: Option<&str>) -> Option<String> {
    let mode = mode.map(short_mode).filter(|m| !m.is_empty());
    let map = map.map(str::trim).filter(|m| !m.is_empty());
    match (map, mode) {
        (Some(m), Some(mo)) => Some(format!("{m} {mo}")),
        (Some(m), None) => Some(m.to_owned()),
        (None, Some(mo)) => Some(mo),
        (None, None) => None,
    }
}

/// The game mode as a short name for the clip: "competitive" becomes "comp".
/// A mode the game names itself — a community mode — travels as it is.
fn short_mode(mode: &str) -> String {
    let m = mode.trim();
    match m.to_ascii_lowercase().as_str() {
        "competitive" => "comp".to_owned(),
        "premier" | "premieres" => "premiere".to_owned(),
        _ => m.to_owned(),
    }
}

/// Names and saves one batch: kills by their count, deaths and markers by name.
fn save_trigger_batch(core: &Arc<Mutex<DaemonCore>>, batch: &PendingBatch) {
    let name = match batch.kind {
        HitKind::Kill => multikill_name(batch.count).to_owned(),
        HitKind::Death | HitKind::Marker | HitKind::Mic => batch.what.clone(),
    };
    let place = place_of(batch.map.as_deref(), batch.mode.as_deref());
    let title = match &place {
        Some(p) => format!("{name} ({p})"),
        None => name,
    };
    let chime = match (batch.kind, batch.count) {
        (HitKind::Kill, 1) => Chime::TriggerKill,
        (HitKind::Kill, 2..=4) => Chime::TriggerMulti,
        (HitKind::Kill, _) => Chime::TriggerAce,
        (HitKind::Death, _) => Chime::TriggerDeath,
        (HitKind::Marker, _) => Chime::TriggerMarker,
        (HitKind::Mic, _) => Chime::TriggerMic,
    };
    let span = match (batch.kills.first(), batch.kills.last()) {
        (Some(first), Some(last)) => last - first,
        _ => 0,
    };
    rewarp::log::info(
        "triggers",
        &format!(
            "{} — {} — saving a clip: {} kills over {}s, round {}",
            batch.game,
            title,
            batch.count,
            span,
            batch.round.map_or("-".to_owned(), |r| r.to_string()),
        ),
    );
    LAST_TRIGGER_CLIP.store(now_unix(), Ordering::Release);
    LAST_TRIGGER_ROUND.store(batch.round.unwrap_or(i32::MIN), Ordering::Release);
    // The moments near the kills go with the clip: the trim stamps the ones
    // that land in what it keeps into the clip's timeline.
    let events = timeline_events();
    if let Err(e) = trigger_save_clip_event(core, batch.post, &title, chime, place.as_deref(), &batch.kills, &events) {
        rewarp::log::warn("triggers", &format!("clip not saved: {e}"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_request_headers_are_found() {
        let buf = b"POST / HTTP/1.1\r\nContent-Length: 5\r\n\r\nhello";
        let end = find_headers_end(buf).expect("headers end");
        assert_eq!(&buf[end + 4..], b"hello");
    }

    #[test]
    fn the_body_length_is_read() {
        assert_eq!(parse_content_length("POST / HTTP/1.1\r\ncontent-length: 42\r\n\r\n"), Some(42));
        assert_eq!(parse_content_length("POST / HTTP/1.1\r\n\r\n"), None);
    }

    #[test]
    fn the_captured_frame_becomes_an_rgba_picture() {
        // BGRA in, RGBA out: blue and red swap, green and alpha stay.
        let frame = rewarp::screenshot::RawFrame {
            width: 2,
            height: 1,
            bgra: vec![10, 20, 30, 255, 40, 50, 60, 255],
        };
        let rgba = bgra_to_image(&frame);
        let a = rgba.get_pixel(0, 0);
        assert_eq!((a[0], a[1], a[2], a[3]), (30, 20, 10, 255));
        let b = rgba.get_pixel(1, 0);
        assert_eq!((b[0], b[1], b[2], b[3]), (60, 50, 40, 255));
    }

    fn test_packet(pts: i64) -> rewarp::ring_buffer::EncodedPacket {
        rewarp::ring_buffer::EncodedPacket {
            track: rewarp::ring_buffer::PacketTrack::Video,
            pts_100ns: pts,
            dts_100ns: pts,
            duration_100ns: 10_000_000,
            is_idr_keyframe: pts == 0,
            data: rewarp::ring_buffer::PacketData::Memory(Arc::from(vec![0_u8])),
        }
    }

    fn kill_payload(kills: i32) -> gsi::Payload {
        let value = serde_json::json!({
            "provider": { "steamid": "76561198000000000" },
            "map": { "name": "de_mirage", "round": 0 },
            "player": {
                "steamid": "76561198000000000",
                "state": { "health": 100 },
                "match_stats": { "kills": kills, "deaths": 0 },
            },
        });
        serde_json::from_value(value).unwrap()
    }

    #[test]
    fn clips_are_named_with_map_and_mode() {
        // The mode behind the map, in short names.
        assert_eq!(place_of(Some("de_mirage"), Some("competitive")).as_deref(), Some("de_mirage comp"));
        assert_eq!(place_of(Some("de_blitz"), Some("wingman")).as_deref(), Some("de_blitz wingman"));
        assert_eq!(place_of(Some("de_mirage"), Some("premier")).as_deref(), Some("de_mirage premiere"));
        // A community mode travels as the game names it.
        assert_eq!(place_of(Some("de_rush"), Some("!rush!")).as_deref(), Some("de_rush !rush!"));
        // Either alone, or neither.
        assert_eq!(place_of(Some("de_mirage"), None).as_deref(), Some("de_mirage"));
        assert_eq!(place_of(None, Some("competitive")).as_deref(), Some("comp"));
        assert_eq!(place_of(None, None), None);
        assert_eq!(place_of(Some("  "), Some("  ")), None);
    }

    /// The game mode a push carries reaches the clip's name, through the
    /// engine's hit.
    #[test]
    fn the_game_mode_reaches_the_clip_name() {
        let rules = [rewarp::triggers::TriggerRule {
            game: rewarp::triggers::CS2_GAME.to_owned(),
            kill: true,
            death: false,
        }];
        let mut engine = rewarp::triggers::engine::Engine::new(&rules);
        let push = |kills: i32| {
            serde_json::from_value(serde_json::json!({
                "provider": { "steamid": "76561198000000000" },
                "map": { "name": "de_mirage", "mode": "competitive", "round": 0 },
                "player": {
                    "steamid": "76561198000000000",
                    "state": { "health": 100 },
                    "match_stats": { "kills": kills, "deaths": 0 },
                },
            }))
            .unwrap()
        };
        engine.observe(&push(0)); // seed
        let out = engine.observe(&push(1)); // the kill
        let hit = out
            .hits
            .iter()
            .find(|h| h.kind == rewarp::triggers::engine::HitKind::Kill)
            .expect("a kill hit");
        assert_eq!(hit.map.as_deref(), Some("de_mirage"));
        assert_eq!(hit.mode.as_deref(), Some("competitive"));
        assert_eq!(place_of(hit.map.as_deref(), hit.mode.as_deref()).as_deref(), Some("de_mirage comp"));
    }

    /// The whole chain a real kill walks: the engine sees it, the timeline keeps
    /// it, and the trim stamps it into the clip it lands in. A link missing here
    /// is what left clips without marks.
    #[test]
    fn a_kill_marks_the_timeline_and_stamps_into_the_clip() {
        let rules = [rewarp::triggers::TriggerRule {
            game: rewarp::triggers::CS2_GAME.to_owned(),
            kill: true,
            death: false,
        }];
        let mut engine = rewarp::triggers::engine::Engine::new(&rules);
        // Seeding, then the counter goes up: a kill.
        engine.observe(&kill_payload(0));
        let out = engine.observe(&kill_payload(1));
        assert!(out.events.iter().any(|e| e.kind == EventKind::Kill), "the engine marks the kill");

        remember_events(&out.events);
        let events = timeline_events();
        assert!(!events.is_empty(), "the timeline keeps the kill");
        let kill_at = events
            .iter()
            .find(|(k, _)| *k == EventKind::Kill)
            .map(|(_, t)| *t)
            .expect("the kill is on the timeline");

        // Footage in the capture clock the buffer uses, 60 s wide around the kill.
        let offset = rewarp::win_ffi::qpc_now_100ns() - rewarp::triggers::now_unix() * 10_000_000;
        let start = (kill_at - 30) * 10_000_000 + offset;
        let packets: Vec<rewarp::ring_buffer::EncodedPacket> =
            (0..600).map(|i| test_packet(start + i as i64 * 10_000_000)).collect();
        let part = rewarp::ring_buffer::FootagePart {
            format: rewarp::ring_buffer::StreamFormat {
                width: 1280,
                height: 720,
                fps: 100,
                codec: rewarp::config::VideoCodec::Hevc,
            },
            packets,
            gaps: rewarp::ring_buffer::Gaps::default(),
            start_100ns: start,
            end_100ns: start + 600 * 10_000_000,
        };
        let trimmed = crate::saving::trim_idle(vec![part], &[kill_at], &events, 5, 3, 5, offset);
        assert_eq!(trimmed.len(), 1, "one part is kept");
        assert!(!trimmed[0].events.is_empty(), "the kill stamps into the clip's timeline");
    }

    fn kill_hit() -> Hit {
        Hit {
            game: "Counter-Strike 2".to_owned(),
            what: "Kill".to_owned(),
            kind: HitKind::Kill,
            round: None,
            map: None,
            mode: None,
        }
    }

    #[test]
    fn close_kills_join_one_clip() {
        let mut q = VecDeque::new();
        place_hit(&mut q, &kill_hit(), 5, 20, 0, i32::MIN, 100);
        place_hit(&mut q, &kill_hit(), 5, 20, 0, i32::MIN, 103); // 3 s later: joins
        place_hit(&mut q, &kill_hit(), 5, 20, 0, i32::MIN, 107); // 4 s after that: joins
        assert_eq!(q.len(), 1);
        assert_eq!(q.back().unwrap().count, 3);
        // A gap longer than the post-buffer starts a new clip.
        place_hit(&mut q, &kill_hit(), 5, 20, 0, i32::MIN, 130);
        assert_eq!(q.len(), 2);
        assert_eq!(q.back().unwrap().count, 1);
    }

    #[test]
    fn kills_of_one_round_join_even_far_apart() {
        let mut q = VecDeque::new();
        let mut first = kill_hit();
        first.round = Some(7);
        place_hit(&mut q, &first, 5, 20, 0, i32::MIN, 100);
        let mut later = kill_hit();
        later.round = Some(7);
        // 40 s later, same round: still one clip, and its kill is remembered.
        place_hit(&mut q, &later, 5, 20, 0, i32::MIN, 140);
        assert_eq!(q.len(), 1);
        let batch = q.back().unwrap();
        assert_eq!(batch.count, 2);
        assert_eq!(batch.kills.len(), 2);
    }

    #[test]
    fn a_death_does_not_join_a_kill_clip() {
        let mut q = VecDeque::new();
        place_hit(&mut q, &kill_hit(), 5, 20, 0, i32::MIN, 100);
        let death = Hit {
            game: "Counter-Strike 2".to_owned(),
            what: "Death".to_owned(),
            kind: HitKind::Death,
            round: None,
            map: None,
            mode: None,
        };
        place_hit(&mut q, &death, 5, 20, 0, i32::MIN, 102);
        assert_eq!(q.len(), 2);
    }

    #[test]
    fn the_wait_holds_deaths_but_never_kills() {
        let mut q = VecDeque::new();
        // A kill is never held by the wait between clips: the round merge is
        // what keeps kills from spamming.
        place_hit(&mut q, &kill_hit(), 5, 20, 100, i32::MIN, 105);
        assert_eq!(q.len(), 1);
        let death = Hit {
            game: "Counter-Strike 2".to_owned(),
            what: "Death".to_owned(),
            kind: HitKind::Death,
            round: None,
            map: None,
            mode: None,
        };
        // A death 5 s after the last clip (wait 20 s) is held.
        place_hit(&mut q, &death, 5, 20, 105, i32::MIN, 110);
        assert_eq!(q.len(), 1);
        // Once the wait has passed, the death goes in.
        place_hit(&mut q, &death, 5, 20, 105, i32::MIN, 126);
        assert_eq!(q.len(), 2);
    }

    #[test]
    fn the_wait_does_not_hold_the_same_round() {
        let mut q = VecDeque::new();
        // The last clip was round 7, saved 5 s ago; the wait is 20 s.
        let mut hit = kill_hit();
        hit.round = Some(7);
        place_hit(&mut q, &hit, 5, 20, 100, 7, 105);
        assert_eq!(q.len(), 1);
    }

    #[test]
    fn a_round_clip_waits_past_the_quiet_deadline() {
        let mut q = VecDeque::new();
        let mut hit = kill_hit();
        hit.round = Some(7);
        place_hit(&mut q, &hit, 5, 20, 0, i32::MIN, 100);
        let batch = q.front().unwrap();
        // 4 s later: quiet, but the round goes on — the clip stays.
        assert!(!is_due(batch, Instant::now(), 104));
        // 65 s after the last kill: the round must have gone on.
        assert!(is_due(batch, Instant::now(), 165));
    }

    #[test]
    fn a_round_clip_with_continuous_kills_saves_by_its_age_limit() {
        let mut q = VecDeque::new();
        let mut hit = kill_hit();
        hit.round = Some(7);
        // Kills every 50 s: never quiet for 60 s, so only the age limit ends it.
        for t in [100, 150, 200, 250, 300] {
            place_hit(&mut q, &hit, 5, 20, 0, i32::MIN, t);
        }
        let batch = q.front().unwrap();
        assert_eq!(batch.count, 5);
        assert!(!is_due(batch, Instant::now(), 305));
        // The first kill is 211 s old: it would leave the replay buffer.
        assert!(is_due(batch, Instant::now(), 311));
    }

    #[test]
    fn a_clip_without_a_round_saves_when_it_goes_quiet() {
        let mut q = VecDeque::new();
        place_hit(&mut q, &kill_hit(), 5, 20, 0, i32::MIN, 100);
        let batch = q.front().unwrap();
        assert!(!is_due(batch, Instant::now(), 102));
        // The quiet deadline (5 s) passed; the round limits do not apply.
        assert!(is_due(batch, Instant::now() + Duration::from_secs(6), 106));
    }

    #[test]
    fn flushing_makes_a_round_clip_due_now() {
        let mut q = VecDeque::new();
        let mut hit = kill_hit();
        hit.round = Some(7);
        place_hit(&mut q, &hit, 5, 20, 0, i32::MIN, 100);
        // What flush_round_batches does when the round ends.
        for b in q.iter_mut() {
            if b.kind == HitKind::Kill && b.round.is_some() {
                b.deadline = Instant::now();
            }
        }
        assert!(is_due(q.front().unwrap(), Instant::now(), 104));
    }
}