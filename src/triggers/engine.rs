//! The trigger engine: holds the game-state watcher and the sound markers, and
//! turns what it sees into clips worth saving. It keeps its own copy of the
//! rules and the active game, so the hot paths (a GSI push, a packet of
//! captured sound) never need the daemon's big lock. Merging close hits and
//! the wait between clips happen on the recorder, where the saves happen.

use crate::clip_event::EventKind;

use super::gsi::{Payload, Watcher};
use super::markers::{self, Marker, MarkerInfo, Matcher};
use super::mic::MicSpike;
use super::{now_unix, TriggerEvent, TriggerRule, CS2_GAME};

/// What kind of thing a hit is, so the recorder can name and merge clips.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HitKind {
    Kill,
    Death,
    /// A sound marker fired; `what` is the marker's name.
    Marker,
    /// The microphone got suddenly loud.
    Mic,
}

/// Something worth a clip.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hit {
    /// The game it happened in.
    pub game: String,
    /// What happened: "Kill", "Death", or the marker's name.
    pub what: String,
    /// The kind of event, for naming and merging.
    pub kind: HitKind,
    /// The round of the game, when it said one; kills of one round join.
    pub round: Option<i32>,
    /// The map of the game, when it said one; it goes into the clip's name.
    pub map: Option<String>,
    /// The game mode, when it said one; it goes into the clip's name too.
    pub mode: Option<String>,
}

/// What happened at a moment, for the clip's timeline: a kind and its time in
/// unix seconds. These are not clip rules; they only mark what the recorder
/// stamps into the clips it saves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TimedEvent {
    pub kind: EventKind,
    pub at_unix: i64,
}

/// What one Game State push gave: the clip hits that pass the rules, the
/// signals that end a batch of kills — the round went on, the player died, or
/// the map changed — and the timeline moments. The signals are not filtered by
/// the rules: a death clip is only saved when the death rule is on, but the
/// death still ends the round's kills and still marks the timeline.
#[derive(Debug, Clone, Default)]
pub struct EngineOutput {
    pub hits: Vec<Hit>,
    /// The round in progress ended: a new round number arrived, or the map changed.
    pub round_over: bool,
    /// The player died; their kills of the round are done.
    pub died: bool,
    /// The first push of a session, or of a new map; anything pending is from
    /// before this.
    pub seeded: bool,
    /// What happened for the timeline: kills and kill-derived marks when their
    /// rule is on, deaths, flashes, MVPs and bombs always.
    pub events: Vec<TimedEvent>,
}

/// How often the marker folder is looked at again, so a marker made in another
/// session shows up without a restart.
const SYNC_EVERY_SECS: i64 = 2;

pub struct Engine {
    watcher: Watcher,
    rules: Vec<TriggerRule>,
    active_game: Option<String>,
    markers: Vec<Marker>,
    live: Vec<(Marker, Matcher)>,
    synced: i64,
    mic: MicSpike,
    mic_on: bool,
}

impl Engine {
    pub fn new(rules: &[TriggerRule]) -> Self {
        let mut engine = Self {
            watcher: Watcher::default(),
            rules: rules.to_vec(),
            active_game: None,
            markers: Vec::new(),
            live: Vec::new(),
            synced: 0,
            mic: MicSpike::default(),
            mic_on: false,
        };
        engine.sync_markers(true);
        engine
    }

    /// New rules from the settings.
    pub fn set_rules(&mut self, rules: &[TriggerRule]) {
        self.rules = rules.to_vec();
    }

    /// Whether a sudden loud moment on the mic saves a clip.
    pub fn set_mic_spike(&mut self, on: bool) {
        self.mic_on = on;
    }

    /// Feeds captured mic sound; a sudden loud moment becomes a "Loud mic" hit.
    pub fn feed_mic(&mut self, pcm: &[u8], now_secs: f64) -> Option<Hit> {
        if !self.mic_on {
            return None;
        }
        if self.mic.feed(pcm, now_secs) {
            let game = self.active_game.clone().unwrap_or_else(|| "Desktop".to_owned());
            return Some(Hit {
                game,
                what: "Loud mic".to_owned(),
                kind: HitKind::Mic,
                round: None,
                map: None,
                mode: None,
            });
        }
        None
    }

    /// Which game is in front; markers only listen to their own game.
    pub fn set_active_game(&mut self, game: Option<&str>) {
        if self.active_game.as_deref() != game {
            self.active_game = game.map(|g| g.to_owned());
        }
    }

    /// Reads a Game State push: a kill or a death of the player, when that
    /// game's rule asks for it, plus what the push tells about the round. Close
    /// ones are merged into one clip later, on the recorder.
    pub fn observe(&mut self, payload: &Payload) -> EngineOutput {
        let observed = self.watcher.observe(payload);
        let (want_kill, want_death) = self
            .rule_for(CS2_GAME)
            .map_or((false, false), |rule| (rule.kill, rule.death));
        let now = now_unix();
        let mut hits = Vec::new();
        let mut events = Vec::new();
        let mut death_marked = false;
        for event in observed.events {
            match event {
                TriggerEvent::Kill => {
                    if want_kill {
                        hits.push(Hit {
                            game: CS2_GAME.to_owned(),
                            what: event.label().to_owned(),
                            kind: HitKind::Kill,
                            round: self.watcher.round(),
                            map: self.watcher.map(),
                            mode: self.watcher.mode(),
                        });
                        // Kills mark the timeline only when their rule is on.
                        events.push(TimedEvent { kind: EventKind::Kill, at_unix: now });
                    }
                }
                TriggerEvent::Death => {
                    death_marked = true;
                    if want_death {
                        hits.push(Hit {
                            game: CS2_GAME.to_owned(),
                            what: event.label().to_owned(),
                            kind: HitKind::Death,
                            round: self.watcher.round(),
                            map: self.watcher.map(),
                            mode: self.watcher.mode(),
                        });
                    }
                    // A death marks the timeline even when no death clip is
                    // asked for: it is where the round's kills ended.
                    events.push(TimedEvent { kind: EventKind::Death, at_unix: now });
                }
            }
        }
        // The switch to spectating is the death too, when no counter said it.
        if observed.died && !death_marked {
            events.push(TimedEvent { kind: EventKind::Death, at_unix: now });
        }
        for (kind, at) in observed.marks {
            // Kill-derived marks (headshot, ace, sniper, knife, flashed or
            // smoked kill) only appear when the kill rule is on; the rest —
            // flash, MVP and the bomb — always mark.
            let kill_kind = matches!(
                kind,
                EventKind::Headshot
                    | EventKind::Ace
                    | EventKind::Sniper
                    | EventKind::Knife
                    | EventKind::FlashedKill
                    | EventKind::SmokedKill
            );
            if want_kill || !kill_kind {
                events.push(TimedEvent { kind, at_unix: at });
            }
        }
        EngineOutput {
            hits,
            round_over: observed.round_over,
            died: observed.died,
            seeded: observed.seeded,
            events,
        }
    }

    /// Feeds captured game sound (48 kHz stereo 16 bit) to every marker of the
    /// active game; the names of the markers that heard their sound come back.
    pub fn feed_audio(&mut self, pcm: &[u8], now_secs: f64) -> Vec<Hit> {
        self.sync_markers(false);
        if self.live.is_empty() {
            return Vec::new();
        }
        let Some(active) = self.active_game.clone() else { return Vec::new() };
        let mono = markers::to_mono(pcm);
        let mut hits = Vec::new();
        for (marker, matcher) in &mut self.live {
            let allowed = self.rules.iter().any(|r| r.game.eq_ignore_ascii_case(&marker.game));
            if !marker.game.eq_ignore_ascii_case(&active) || !allowed {
                continue;
            }
            if matcher.feed(&mono, now_secs) {
                matcher.fired(now_secs);
                hits.push(Hit {
                    game: marker.game.clone(),
                    what: marker.name.clone(),
                    kind: HitKind::Marker,
                    round: None,
                    map: None,
                    mode: None,
                });
            }
        }
        hits
    }

    /// What the window shows about the stored markers.
    pub fn marker_infos(&self) -> Vec<MarkerInfo> {
        markers::infos(&self.markers)
    }

    /// Adds or removes a marker file, then reloads from disk.
    pub fn refresh_markers(&mut self) {
        self.sync_markers(true);
    }

    fn rule_for(&self, game: &str) -> Option<&TriggerRule> {
        self.rules.iter().find(|r| r.game.eq_ignore_ascii_case(game))
    }

    fn sync_markers(&mut self, force: bool) {
        let now = now_unix();
        if !force && now - self.synced < SYNC_EVERY_SECS {
            return;
        }
        self.synced = now;
        self.markers = markers::load_markers(&markers::markers_dir());
        // Rebuild the live matchers only when the set actually changed, so the
        // captured sound is not thrown away every couple of seconds.
        let fingerprint: Vec<(String, i64)> =
            self.markers.iter().map(|m| (m.name.clone(), m.created_unix)).collect();
        let same = self
            .live
            .iter()
            .map(|(m, _)| (m.name.clone(), m.created_unix))
            .collect::<Vec<_>>()
            == fingerprint;
        if !same {
            self.live = self.markers.iter().cloned().map(|m| (m.clone(), Matcher::new(m.frames.clone()))).collect();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn payload(map: &str, kills: i32, deaths: i32, health: i32) -> Payload {
        let value = serde_json::json!({
            "map": { "name": map },
            "player": {
                "steamid": "76561198000000000",
                "state": { "health": health },
                "match_stats": { "kills": kills, "deaths": deaths },
            },
        });
        serde_json::from_value(value).unwrap()
    }

    fn flashed_payload(map: &str, kills: i32, deaths: i32, health: i32, flashed: i32) -> Payload {
        let value = serde_json::json!({
            "map": { "name": map },
            "player": {
                "steamid": "76561198000000000",
                "state": { "health": health, "flashed": flashed },
                "match_stats": { "kills": kills, "deaths": deaths },
            },
        });
        serde_json::from_value(value).unwrap()
    }

    #[test]
    fn every_kill_needs_its_rule_and_comes_through() {
        let rules = [TriggerRule { game: CS2_GAME.to_owned(), kill: true, death: false }];
        let mut engine = Engine::new(&rules);
        engine.set_active_game(Some(CS2_GAME));
        engine.observe(&payload("de_mirage", 0, 0, 100)); // seed
        let first = engine.observe(&payload("de_mirage", 1, 0, 100));
        assert_eq!(first.hits.len(), 1);
        // A kill also marks the timeline.
        assert_eq!(first.events.iter().filter(|e| e.kind == EventKind::Kill).count(), 1);
        // Close kills all come through; the recorder merges them into one clip.
        assert_eq!(engine.observe(&payload("de_mirage", 2, 0, 100)).hits.len(), 1);
        assert_eq!(engine.observe(&payload("de_mirage", 3, 0, 100)).hits.len(), 1);
    }

    #[test]
    fn a_death_without_its_rule_is_held() {
        let rules = [TriggerRule { game: CS2_GAME.to_owned(), kill: true, death: false }];
        let mut engine = Engine::new(&rules);
        engine.set_active_game(Some(CS2_GAME));
        engine.observe(&payload("de_mirage", 0, 0, 100));
        assert!(engine.observe(&payload("de_mirage", 0, 1, 100)).hits.is_empty());
        let dead = engine.observe(&payload("de_mirage", 0, 1, 0));
        assert!(dead.hits.is_empty());
        // The death still ends the round's kills, rule or no rule.
        assert!(dead.died);
        // And it marks the timeline even without the clip rule.
        assert_eq!(dead.events.iter().filter(|e| e.kind == EventKind::Death).count(), 1);
    }

    #[test]
    fn a_flash_jump_marks_the_timeline_and_the_decay_does_not() {
        let rules = [TriggerRule { game: CS2_GAME.to_owned(), kill: true, death: false }];
        let mut engine = Engine::new(&rules);
        engine.set_active_game(Some(CS2_GAME));
        engine.observe(&flashed_payload("de_mirage", 0, 0, 100, 0)); // seed
        assert!(engine.observe(&flashed_payload("de_mirage", 0, 0, 100, 0)).events.is_empty());
        // The level jumps: a flashbang hit.
        let flashed = engine.observe(&flashed_payload("de_mirage", 0, 0, 100, 200));
        assert_eq!(flashed.events.len(), 1);
        assert_eq!(flashed.events[0].kind, EventKind::Flash);
        // The level decays after: no new flash.
        assert!(engine.observe(&flashed_payload("de_mirage", 0, 0, 100, 120)).events.is_empty());
    }
}