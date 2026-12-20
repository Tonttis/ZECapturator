//! In-game triggers on the recorder side: a small listener that reads the
//! game's Game State pushes, and the dispatch that turns a hit into a clip.
//! Nothing here touches the game — it only listens and saves.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use rewarp::triggers::engine::Hit;
use rewarp::triggers::gsi;
use rewarp::triggers::GSI_PORT;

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

/// Saves a clip for each hit, after the trigger's post-buffer so the moment
/// stays in the clip. Never holds the core lock while it waits or writes.
pub(super) fn dispatch_hits(core: &Arc<Mutex<DaemonCore>>, hits: Vec<Hit>) {
    let post = core.lock().ok().map(|g| g.config.trigger_post_buffer_secs);
    let Some(post) = post else { return };
    for hit in hits {
        rewarp::log::info("triggers", &format!("{} — {} — saving a clip", hit.game, hit.what));
        if let Err(e) = trigger_save_clip_post(core, Some(post)) {
            rewarp::log::warn("triggers", &format!("clip not saved: {e}"));
        }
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
}