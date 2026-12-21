//! In-game triggers on the recorder side: a small listener that reads the
//! game's Game State pushes, and the queue that turns hits into clips. Kills
//! that land close together become one clip ("Kill", "2K", "3K", "4K", "Ace");
//! the wait between clips keeps it from spamming. Nothing here touches the
//! game — it only listens and saves.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicI64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use rewarp::triggers::engine::{Hit, HitKind};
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
    let hits = {
        let mut g = match core.lock() {
            Ok(g) => g,
            Err(_) => return,
        };
        g.triggers.observe(payload)
    };
    if !hits.is_empty() {
        dispatch_hits(core, hits);
    }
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
    /// When each kill of the batch happened, to trim the idle around them.
    kills: Vec<i64>,
}

static QUEUE: Mutex<VecDeque<PendingBatch>> = Mutex::new(VecDeque::new());
/// Unix seconds when the last trigger clip began saving; the wait between
/// clips is measured from here.
static LAST_TRIGGER_CLIP: AtomicI64 = AtomicI64::new(0);
/// The round of the last trigger clip; the wait does not hold its kills.
static LAST_TRIGGER_ROUND: AtomicI32 = AtomicI32::new(i32::MIN);
/// Never let the queue grow without end when hits pile up.
const MAX_QUEUE: usize = 4;
/// Seconds between two kills of the same round that still join one clip.
const ROUND_GAP_SECS: i64 = 60;
/// One clip names at most an Ace; further kills start a new clip.
const MAX_COUNT: usize = 5;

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

/// Where one hit goes: joined to the last batch, queued as a new one, or held
/// back by the wait between clips. Kills of the same round join even when they
/// are far apart; the wait does not hold them. `last_clip` is when the last
/// clip began saving; `now` is in unix seconds.
fn place_hit(q: &mut VecDeque<PendingBatch>, hit: &Hit, post: u32, cooldown: i64, last_clip: i64, last_round: i32, now: i64) {
    if let Some(b) = q.back_mut() {
        let close = now - b.last_unix <= i64::from(post);
        let same_round = b.round.is_some() && b.round == hit.round;
        if b.game == hit.game
            && b.kind == hit.kind
            && b.what == hit.what
            && b.count < MAX_COUNT
            && (close || (same_round && now - b.last_unix <= ROUND_GAP_SECS))
        {
            // The action went on: one more of the same in the same clip.
            b.count += 1;
            b.last_unix = now;
            b.deadline = Instant::now() + Duration::from_secs(u64::from(post));
            if hit.kind == HitKind::Kill {
                b.kills.push(now);
            }
            return;
        }
    }
    let same_round = hit.round.is_some_and(|r| r == last_round);
    if now - last_clip < cooldown && !same_round {
        rewarp::log::info("triggers", &format!("{} — {} — the wait between clips has not passed", hit.game, hit.what));
        return;
    }
    if q.len() >= MAX_QUEUE {
        q.pop_front();
    }
    q.push_back(PendingBatch {
        game: hit.game.clone(),
        kind: hit.kind,
        what: hit.what.clone(),
        count: 1,
        last_unix: now,
        deadline: Instant::now() + Duration::from_secs(u64::from(post)),
        post,
        round: hit.round,
        map: hit.map.clone(),
        kills: if hit.kind == HitKind::Kill { vec![now] } else { Vec::new() },
    });
}

/// Saves queued trigger clips one at a time, each after the action has gone
/// quiet. One save at a time, so clips never collide.
pub(super) fn run_trigger_queue(core: &Arc<Mutex<DaemonCore>>, stop: &Arc<AtomicBool>) {
    while !stop.load(Ordering::Acquire) {
        let due = {
            let mut q = QUEUE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            match q.front() {
                Some(b) if b.deadline <= Instant::now() => q.pop_front(),
                _ => None,
            }
        };
        match due {
            Some(batch) => save_trigger_batch(core, &batch),
            None => thread::sleep(Duration::from_millis(100)),
        }
    }
}

/// Names and saves one batch: kills by their count, deaths and markers by name.
fn save_trigger_batch(core: &Arc<Mutex<DaemonCore>>, batch: &PendingBatch) {
    let name = match batch.kind {
        HitKind::Kill => multikill_name(batch.count).to_owned(),
        HitKind::Death | HitKind::Marker | HitKind::Mic => batch.what.clone(),
    };
    let title = match &batch.map {
        Some(m) => format!("{name} ({m})"),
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
    rewarp::log::info("triggers", &format!("{} — {} — saving a clip", batch.game, title));
    LAST_TRIGGER_CLIP.store(now_unix(), Ordering::Release);
    LAST_TRIGGER_ROUND.store(batch.round.unwrap_or(i32::MIN), Ordering::Release);
    if let Err(e) = trigger_save_clip_event(core, batch.post, &title, chime, batch.map.as_deref(), &batch.kills) {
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

    fn kill_hit() -> Hit {
        Hit {
            game: "Counter-Strike 2".to_owned(),
            what: "Kill".to_owned(),
            kind: HitKind::Kill,
            round: None,
            map: None,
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
        };
        place_hit(&mut q, &death, 5, 20, 0, i32::MIN, 102);
        assert_eq!(q.len(), 2);
    }

    #[test]
    fn the_wait_between_clips_holds_new_ones() {
        let mut q = VecDeque::new();
        // The last clip began saving 5 s ago; the wait is 20 s.
        place_hit(&mut q, &kill_hit(), 5, 20, 100, i32::MIN, 105);
        assert!(q.is_empty());
        // Once the wait has passed, the clip goes in.
        place_hit(&mut q, &kill_hit(), 5, 20, 100, i32::MIN, 121);
        assert_eq!(q.len(), 1);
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
}