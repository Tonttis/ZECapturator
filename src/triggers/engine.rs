//! The trigger engine: holds the game-state watcher, the cooldown gate and the
//! sound markers, and turns what it sees into clips worth saving. It keeps its
//! own copy of the rules and the active game, so the hot paths (a GSI push, a
//! packet of captured sound) never need the daemon's big lock.

use super::gsi::{Payload, Watcher};
use super::markers::{self, Marker, MarkerInfo, Matcher};
use super::{now_unix, TriggerEvent, TriggerGate, TriggerRule, CS2_GAME};

/// Something worth a clip, already past the cooldown gate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hit {
    /// The game it happened in.
    pub game: String,
    /// What happened: "Kill", "Death", or the marker's name.
    pub what: String,
}

/// How often the marker folder is looked at again, so a marker made in another
/// session shows up without a restart.
const SYNC_EVERY_SECS: i64 = 2;

pub struct Engine {
    watcher: Watcher,
    gate: TriggerGate,
    rules: Vec<TriggerRule>,
    active_game: Option<String>,
    markers: Vec<Marker>,
    live: Vec<(Marker, Matcher)>,
    synced: i64,
}

impl Engine {
    pub fn new(rules: &[TriggerRule], cooldown_secs: u32) -> Self {
        let mut engine = Self {
            watcher: Watcher::default(),
            gate: TriggerGate::new(cooldown_secs),
            rules: rules.to_vec(),
            active_game: None,
            markers: Vec::new(),
            live: Vec::new(),
            synced: 0,
        };
        engine.sync_markers(true);
        engine
    }

    /// New rules and cooldown from the settings.
    pub fn set_rules(&mut self, rules: &[TriggerRule], cooldown_secs: u32) {
        if self.gate.cooldown_secs != i64::from(cooldown_secs) {
            self.gate = TriggerGate::new(cooldown_secs);
        }
        self.rules = rules.to_vec();
    }

    /// Which game is in front; markers only listen to their own game.
    pub fn set_active_game(&mut self, game: Option<&str>) {
        if self.active_game.as_deref() != game {
            self.active_game = game.map(|g| g.to_owned());
        }
    }

    /// Reads a Game State push: a kill or a death of the player, when that
    /// game's rule asks for it and the cooldown has passed.
    pub fn observe(&mut self, payload: &Payload) -> Vec<Hit> {
        let events = self.watcher.observe(payload);
        if events.is_empty() {
            return Vec::new();
        }
        let Some(rule) = self.rule_for(CS2_GAME) else { return Vec::new() };
        let (want_kill, want_death) = (rule.kill, rule.death);
        let now = now_unix();
        events
            .into_iter()
            .filter(|event| match event {
                TriggerEvent::Kill => want_kill,
                TriggerEvent::Death => want_death,
            })
            .filter_map(|event| {
                if !self.gate.allow(CS2_GAME, now) {
                    return None;
                }
                Some(Hit { game: CS2_GAME.to_owned(), what: event.label().to_owned() })
            })
            .collect()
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
            // Field-level borrows: the rules and the gate are separate from the
            // live matchers being fed here.
            let allowed = self.rules.iter().any(|r| r.game.eq_ignore_ascii_case(&marker.game));
            if !marker.game.eq_ignore_ascii_case(&active) || !allowed {
                continue;
            }
            if matcher.feed(&mono, now_secs) {
                if self.gate.allow(&marker.game, now_unix()) {
                    matcher.fired(now_secs);
                    hits.push(Hit { game: marker.game.clone(), what: marker.name.clone() });
                }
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

    #[test]
    fn a_kill_needs_its_rule_and_the_cooldown() {
        let mut engine = Engine::new(&[TriggerRule { game: CS2_GAME.to_owned(), kill: true, death: false }], 20);
        engine.set_active_game(Some(CS2_GAME));
        engine.observe(&payload("de_mirage", 0, 0, 100)); // seed
        assert_eq!(engine.observe(&payload("de_mirage", 1, 0, 100)).len(), 1);
        // Cooldown: the next kill is held back.
        assert!(engine.observe(&payload("de_mirage", 2, 0, 100)).is_empty());
    }

    #[test]
    fn a_death_without_its_rule_is_held() {
        let engine_rules = [TriggerRule { game: CS2_GAME.to_owned(), kill: true, death: false }];
        let mut engine = Engine::new(&engine_rules, 5);
        engine.set_active_game(Some(CS2_GAME));
        engine.observe(&payload("de_mirage", 0, 0, 100));
        assert!(engine.observe(&payload("de_mirage", 0, 1, 100)).is_empty());
        assert!(engine.observe(&payload("de_mirage", 0, 1, 0)).is_empty());
    }
}