//! Game State Integration: Valve titles push game state to a local listener as
//! JSON. The payload carries the player's own counters — match kills and
//! deaths, health — so a kill is a counter going up between two pushes, and
//! nothing is read from the game. The listener answers every push with 200 and
//! drops what it cannot use.

use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::clip_event::EventKind;

use super::{now_unix, TriggerEvent};

/// The parts of a push that matter here. Everything else in the payload is
/// ignored.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Payload {
    #[serde(default)]
    pub provider: Option<ProviderNode>,
    #[serde(default)]
    pub map: Option<MapNode>,
    #[serde(default)]
    pub round: Option<RoundNode>,
    #[serde(default)]
    pub player: Option<PlayerNode>,
}

/// The round in progress: its phase, the bomb state and who won. The bomb is
/// left out until it is planted, so an empty `bomb` means not planted. This
/// section belongs to the match, not the player, so it stays valid while the
/// player block shows a spectated teammate.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct RoundNode {
    #[serde(default)]
    pub phase: String,
    #[serde(default)]
    pub bomb: String,
    #[serde(default)]
    pub win_team: String,
}

/// The client sending the push. Its steamid is the user's, always — even when
/// the player block shows a spectated teammate.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct ProviderNode {
    #[serde(default)]
    pub steamid: String,
}

/// The map and its round counter. `map.round` is the number of rounds already
/// finished; it goes up as soon as a round ends, so a change of it ends the
/// round the kills belong to. (CS2's `round` section carries no number.)
#[derive(Debug, Clone, Default, Deserialize)]
pub struct MapNode {
    #[serde(default)]
    pub name: String,
    /// The game mode: "competitive", "wingman", "custom", or a community
    /// mode's own name. It goes into the clip's name.
    #[serde(default)]
    pub mode: String,
    #[serde(default)]
    pub round: i32,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct PlayerNode {
    #[serde(default)]
    pub steamid: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub state: StateNode,
    #[serde(default)]
    pub weapons: Option<WeaponsNode>,
    #[serde(default, rename = "match_stats")]
    pub match_stats: MatchStatsNode,
}

impl PlayerNode {
    /// The weapon in hand right now, when the push says which one it is.
    pub fn active_weapon(&self) -> Option<&WeaponNode> {
        match &self.weapons {
            Some(WeaponsNode::List(list)) => list.values().find(|w| w.state == "active"),
            _ => None,
        }
    }
}

/// The weapons a player carries, as `weapon_0`, `weapon_1`, ... Some pushes
/// put something else there; those are kept as they are and simply ignored.
#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub enum WeaponsNode {
    List(std::collections::HashMap<String, WeaponNode>),
    Other(serde_json::Value),
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct WeaponNode {
    /// For example `weapon_awp`, `weapon_ak47`, `weapon_knife_t`.
    #[serde(default)]
    pub name: String,
    /// `active`, `holstered` or `reloading`.
    #[serde(default)]
    pub state: String,
}

/// The sniper rifles: the AWP, the SSG 08, the SCAR-20 and the G3SG1. Matched
/// by name because the weapon type is not always sent.
pub fn is_sniper_rifle(name: &str) -> bool {
    name.starts_with("weapon_awp") || name.starts_with("weapon_ssg") || name.starts_with("weapon_scar") || name.starts_with("weapon_g3sg")
}

/// The knife and its variants, matched by name.
pub fn is_knife(name: &str) -> bool {
    name.contains("knife")
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct StateNode {
    #[serde(default)]
    pub health: i32,
    /// How blinded the player is, 0-255. It jumps when a flashbang hits and
    /// then decays, so a jump up between two pushes is a new flash.
    #[serde(default)]
    pub flashed: i32,
    /// How far inside a smoke the player is, 0-255.
    #[serde(default)]
    pub smoked: i32,
    /// Kills this round; it resets when the round starts.
    #[serde(default)]
    pub round_kills: i32,
    /// Headshot kills this round; it resets when the round starts.
    #[serde(default)]
    pub round_killhs: i32,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct MatchStatsNode {
    #[serde(default)]
    pub kills: i32,
    #[serde(default)]
    pub deaths: i32,
    /// MVP awards of the whole match.
    #[serde(default)]
    pub mvps: i32,
}

/// Turns pushes into events. The first push of a session and the first of a
/// new map only set the counters, so joining mid-match or after a map change
/// never fires.
#[derive(Debug, Clone, Default)]
pub struct Watcher {
    seen: usize,
    last_map: Option<String>,
    /// The game mode of the last push that named one.
    last_mode: Option<String>,
    round: Option<i32>,
    last_kills: i32,
    last_deaths: i32,
    last_health: i32,
    last_flashed: i32,
    last_mvps: i32,
    last_round_killhs: i32,
    last_round_kills: i32,
    last_bomb: String,
    /// Whether the last push showed a spectated teammate instead of the user.
    spectating: bool,
}

/// How much the flash level must jump between two pushes for it to be a new
/// flashbang hit; small changes are the level decaying or a graze.
const FLASH_RISE: i32 = 16;
/// How blinded or smoky the player must be for a kill to count as made while
/// flashed or in a smoke; the same bar as a new flash.
const EFFECT_HIT: i32 = 16;
/// The fifth kill of one round is the Ace.
const ACE_KILLS: i32 = 5;

/// What one push gave: the clip events, the signals that tell the recorder
/// a batch of kills is over — the round went on, the player died, or the map
/// changed — and the timeline moments. The signals come from the state itself,
/// so they arrive even when the death rule is off.
#[derive(Debug, Clone, Default)]
pub struct Observed {
    pub events: Vec<TriggerEvent>,
    /// The round of the previous push ended because this push is in a new one.
    pub round_over: bool,
    /// The player died: their kills of the round are done.
    pub died: bool,
    /// The first push of a session, or of a new map; anything pending is from
    /// before this.
    pub seeded: bool,
    /// Timeline moments: a kind and its time in unix seconds. The engine
    /// decides which of them mark a clip.
    pub marks: Vec<(EventKind, i64)>,
}

impl Watcher {
    pub fn observe(&mut self, payload: &Payload) -> Observed {
        let now = now_unix();
        let map = payload.map.as_ref().map(|m| m.name.clone());
        let seed = self.seen == 0 || map != self.last_map;
        self.last_map = map;
        // The mode travels with the map; a push without one keeps the last.
        if let Some(mode) = payload.map.as_ref().map(|m| m.mode.as_str()).filter(|m| !m.is_empty()) {
            self.last_mode = Some(mode.to_owned());
        }
        // The round counter lives in the map section: rounds already finished,
        // going up as soon as a round ends. A push without a map keeps the last
        // known one; the round ends only when the game says a different one.
        let round = payload.map.as_ref().map(|m| m.round);
        let round_over = !seed && self.round.is_some() && round.is_some() && round != self.round;
        if round.is_some() {
            self.round = round;
        }
        self.seen += 1;
        let mut marks: Vec<(EventKind, i64)> = Vec::new();

        // The bomb state belongs to the match, not the player, so it is read
        // even while the player block shows a spectated teammate. The bomb is
        // left out until it is planted; only planted and exploded are moments.
        let bomb = payload.round.as_ref().map_or("", |r| r.bomb.as_str());
        if !seed {
            if bomb == "planted" && self.last_bomb != "planted" {
                marks.push((EventKind::BombPlanted, now));
            }
            if bomb == "exploded" && self.last_bomb != "exploded" {
                marks.push((EventKind::BombExploded, now));
            }
        }
        self.last_bomb = bomb.to_owned();

        // After a death CS2 puts the spectated teammate in the player block,
        // with their stats. Only the user's own block counts; the switch to
        // spectating is the death that ends the round's kills.
        let watching_other = match (payload.provider.as_ref(), payload.player.as_ref()) {
            (Some(prov), Some(play)) => {
                !prov.steamid.is_empty() && !play.steamid.is_empty() && play.steamid != prov.steamid
            }
            _ => false,
        };
        let just_died = watching_other && !self.spectating && !seed;
        self.spectating = watching_other;

        if watching_other {
            // The teammate's stats: nothing here is the user's. The counters
            // stay put, so the user's own kills are not missed when they come
            // back next round. The bomb marks above still apply.
            return Observed { events: Vec::new(), round_over, died: just_died, seeded: seed, marks };
        }

        let Some(player) = &payload.player else {
            return Observed { events: Vec::new(), round_over, died: false, seeded: seed, marks };
        };
        let (kills, deaths, health) =
            (player.match_stats.kills, player.match_stats.deaths, player.state.health);

        let mut events = Vec::new();
        let mut died = just_died;
        if !seed {
            // What was in hand and what the player was under at the kill.
            let sniper = player.active_weapon().is_some_and(|w| is_sniper_rifle(&w.name));
            let knife = player.active_weapon().is_some_and(|w| is_knife(&w.name));
            // A push can carry several kills at once; each one counts.
            while self.last_kills < kills {
                events.push(TriggerEvent::Kill);
                self.last_kills += 1;
                if sniper {
                    marks.push((EventKind::Sniper, now));
                }
                if knife {
                    marks.push((EventKind::Knife, now));
                }
                if player.state.flashed > EFFECT_HIT {
                    marks.push((EventKind::FlashedKill, now));
                }
                if player.state.smoked > EFFECT_HIT {
                    marks.push((EventKind::SmokedKill, now));
                }
            }
            if deaths > self.last_deaths || (self.last_health > 0 && health == 0) {
                events.push(TriggerEvent::Death);
                died = true;
            }
        }
        // The round counters and the MVPs: tracked on every push, so joining
        // mid-round never fires what already happened; only a real change
        // after the seed marks. The headshot counter resets when the round
        // starts, so a lower value is the reset. The ace is the crossing of
        // five kills of one round.
        let hsk = player.state.round_killhs;
        let rk = player.state.round_kills;
        let mvps = player.match_stats.mvps;
        if !seed {
            if hsk > self.last_round_killhs {
                for _ in self.last_round_killhs..hsk {
                    marks.push((EventKind::Headshot, now));
                }
            }
            if self.last_round_kills < ACE_KILLS && rk >= ACE_KILLS {
                marks.push((EventKind::Ace, now));
            }
            for _ in self.last_mvps..mvps {
                marks.push((EventKind::Mvp, now));
            }
        }
        self.last_round_killhs = hsk;
        self.last_round_kills = rk;
        self.last_mvps = mvps;
        // The flash level jumps when a flashbang hits and decays after; a jump
        // up between two pushes is a new flash, not the decay.
        if !seed && player.state.flashed > self.last_flashed + FLASH_RISE {
            marks.push((EventKind::Flash, now));
        }
        self.last_kills = kills;
        self.last_deaths = deaths;
        self.last_health = health;
        self.last_flashed = player.state.flashed;
        Observed { events, round_over, died, seeded: seed, marks }
    }

    /// The round of the last push, when the game said one.
    pub fn round(&self) -> Option<i32> {
        self.round
    }

    /// The map of the last push, when the game said one.
    pub fn map(&self) -> Option<String> {
        self.last_map.clone()
    }

    /// The game mode of the last push, when the game said one.
    pub fn mode(&self) -> Option<String> {
        self.last_mode.clone()
    }
}

/// The cfg file CS2 reads on launch: `gamestate_integration_*.cfg` in its cfg
/// directory, pointing at the listener. Only the sections that matter here are
/// asked for. The quoted keys must not carry spaces inside the quotes — CS2's
/// KeyValues parser then drops the whole data block.
pub fn cfg_text(port: u16) -> String {
    let mut out = String::with_capacity(256);
    out.push_str("\"Rewarp Integration Configuration\"\n{\n");
    out.push_str(&format!("    \"uri\"          \"http://localhost:{port}/\"\n"));
    out.push_str("    \"timeout\"      \"5.0\"\n");
    out.push_str("    \"buffer\"       \"0.1\"\n");
    out.push_str("    \"throttle\"     \"0.1\"\n");
    out.push_str("    \"heartbeat\"    \"2.0\"\n");
    out.push_str("    \"data\"\n    {\n");
    // `provider` carries the user's steamid, so a spectated teammate's block
    // can be told apart from the user's own. `round` carries the bomb state,
    // `player_weapons` the weapon in hand, so kills can be told from headshots
    // and sniper kills.
    for key in ["provider", "player_id", "player_state", "player_weapons", "player_match_stats", "map", "round"] {
        out.push_str(&format!("        \"{key}\"{}\"1\"\n", " ".repeat(26 - key.len())));
    }
    out.push_str("    }\n}\n");
    out
}

pub const CFG_FILE: &str = "gamestate_integration_rewarp.cfg";

/// Where CS2 keeps its cfg files, or `None` when CS2 is not installed.
pub fn cs2_cfg_dir() -> Option<PathBuf> {
    let steam = steam_root()?;
    for library in steam_libraries(&steam) {
        let manifest = library.join("steamapps").join("appmanifest_730.acf");
        let Ok(text) = std::fs::read_to_string(&manifest) else { continue };
        let installdir = parse_installdir(&text).unwrap_or_else(|| "Counter-Strike Global Offensive".to_owned());
        let game = library.join("steamapps").join("common").join(installdir);
        if game.join("game/csgo/pak01_dir.vpk").is_file() {
            return Some(game.join("game/csgo/cfg"));
        }
    }
    None
}

/// Writes the cfg into the CS2 cfg directory.
pub fn write_cfg(port: u16) -> Result<PathBuf, String> {
    let dir = cs2_cfg_dir().ok_or("Counter-Strike 2 was not found in any Steam library")?;
    std::fs::create_dir_all(&dir).map_err(|e| format!("CS2 cfg folder: {e}"))?;
    let path = dir.join(CFG_FILE);
    std::fs::write(&path, cfg_text(port)).map_err(|e| format!("CS2 cfg file: {e}"))?;
    Ok(path)
}

/// Removes the cfg file Rewarp wrote.
pub fn remove_cfg() -> bool {
    let Some(dir) = cs2_cfg_dir() else { return false };
    std::fs::remove_file(dir.join(CFG_FILE)).is_ok()
}

fn steam_root() -> Option<PathBuf> {
    use windows::Win32::System::Registry::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
    for (hive, key, name) in [
        (HKEY_CURRENT_USER, r"Software\Valve\Steam", "SteamPath"),
        (HKEY_LOCAL_MACHINE, r"SOFTWARE\Valve\Steam", "InstallPath"),
        (HKEY_LOCAL_MACHINE, r"SOFTWARE\WOW6432Node\Valve\Steam", "InstallPath"),
    ] {
        if let Some(p) = crate::win_ffi::reg_string(hive, key, name) {
            let path = PathBuf::from(p);
            if path.is_dir() {
                return Some(path);
            }
        }
    }
    None
}

/// Every Steam library folder, the root first.
fn steam_libraries(steam: &Path) -> Vec<PathBuf> {
    let mut libraries = vec![steam.to_path_buf()];
    let Ok(text) = std::fs::read_to_string(steam.join("steamapps").join("libraryfolders.vdf")) else {
        return libraries;
    };
    for path in parse_vdf_paths(&text) {
        let p = PathBuf::from(path);
        if p.is_dir() && !libraries.contains(&p) {
            libraries.push(p);
        }
    }
    libraries
}

/// Every `"path" "..."` value of a library folder file; Steam doubles the
/// backslashes.
fn parse_vdf_paths(text: &str) -> Vec<String> {
    let mut paths = Vec::new();
    for line in text.lines() {
        let mut it = line.split('"').filter(|s| !s.trim().is_empty());
        if it.next().map(|k| k.trim()) != Some("path") {
            continue;
        }
        if let Some(value) = it.next() {
            paths.push(value.replace("\\\\", "\\"));
        }
    }
    paths
}

/// The `"installdir"` of an app manifest.
fn parse_installdir(text: &str) -> Option<String> {
    for line in text.lines() {
        let mut it = line.split('"').filter(|s| !s.trim().is_empty());
        if it.next().map(|k| k.trim()) != Some("installdir") {
            continue;
        }
        return it.next().map(|v| v.replace("\\\\", "\\"));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const USER: &str = "76561198000000000";
    const OTHER: &str = "76561198000000001";

    fn payload(map: Option<&str>, kills: i32, deaths: i32, health: i32) -> Payload {
        build(map, 0, USER, USER, kills, deaths, health)
    }

    fn payload_round(map: Option<&str>, round: i32, kills: i32, deaths: i32, health: i32) -> Payload {
        build(map, round, USER, USER, kills, deaths, health)
    }

    fn payload_spectating(map: Option<&str>, round: i32, kills: i32, deaths: i32, health: i32) -> Payload {
        build(map, round, USER, OTHER, kills, deaths, health)
    }

    fn build(map: Option<&str>, round: i32, provider: &str, player_id: &str, kills: i32, deaths: i32, health: i32) -> Payload {
        let map_node = match map {
            Some(m) => serde_json::json!({ "name": m, "round": round }),
            None => serde_json::Value::Null,
        };
        let value = serde_json::json!({
            "provider": { "steamid": provider },
            "map": map_node,
            "player": {
                "steamid": player_id,
                "state": { "health": health },
                "match_stats": { "kills": kills, "deaths": deaths },
            },
        });
        serde_json::from_value(value).unwrap()
    }

    #[test]
    fn joining_mid_match_does_not_fire() {
        let mut w = Watcher::default();
        assert!(w.observe(&payload(Some("de_mirage"), 7, 2, 100)).events.is_empty());
        assert!(w.observe(&payload(Some("de_mirage"), 7, 2, 100)).events.is_empty());
    }

    #[test]
    fn a_kill_and_a_death_are_events() {
        let mut w = Watcher::default();
        w.observe(&payload(Some("de_mirage"), 0, 0, 100));
        assert_eq!(w.observe(&payload(Some("de_mirage"), 1, 0, 100)).events, vec![TriggerEvent::Kill]);
        assert_eq!(w.observe(&payload(Some("de_mirage"), 1, 1, 100)).events, vec![TriggerEvent::Death]);
        assert_eq!(w.observe(&payload(Some("de_mirage"), 1, 1, 0)).events, vec![TriggerEvent::Death]);
    }

    #[test]
    fn the_round_ends_when_the_counter_goes_up() {
        let mut w = Watcher::default();
        // The first round: the counter of finished rounds is 0.
        w.observe(&payload_round(Some("de_mirage"), 0, 0, 0, 100));
        // The same round goes on: nothing ended.
        let same = w.observe(&payload_round(Some("de_mirage"), 0, 1, 0, 100));
        assert!(!same.round_over);
        assert_eq!(same.events, vec![TriggerEvent::Kill]);
        // The round ended: the counter went up.
        let next = w.observe(&payload_round(Some("de_mirage"), 1, 1, 0, 100));
        assert!(next.round_over);
        assert_eq!(w.round(), Some(1));
    }

    #[test]
    fn dying_is_a_signal_even_when_it_fires_no_event() {
        let mut w = Watcher::default();
        w.observe(&payload_round(Some("de_mirage"), 0, 0, 0, 100));
        let dead = w.observe(&payload_round(Some("de_mirage"), 0, 0, 1, 0));
        assert!(dead.died);
        assert_eq!(dead.events, vec![TriggerEvent::Death]);
    }

    #[test]
    fn a_spectated_teammates_kills_are_not_the_users() {
        let mut w = Watcher::default();
        // The user plays and gets a kill.
        w.observe(&payload_round(Some("de_mirage"), 0, 0, 0, 100));
        let kill = w.observe(&payload_round(Some("de_mirage"), 0, 1, 0, 100));
        assert_eq!(kill.events, vec![TriggerEvent::Kill]);
        // The user dies: the player block becomes the spectated teammate,
        // whose kills climb. None of them are the user's, and the switch to
        // spectating is the death that ends the round's kills.
        let spectating = w.observe(&payload_spectating(Some("de_mirage"), 0, 5, 0, 100));
        assert!(spectating.died);
        assert!(spectating.events.is_empty());
        // More teammate kills: still nothing of the user's.
        let more = w.observe(&payload_spectating(Some("de_mirage"), 0, 7, 0, 100));
        assert!(more.events.is_empty());
        // Back next round, the user's own counters resume where they were.
        let back = w.observe(&payload_round(Some("de_mirage"), 1, 2, 0, 100));
        assert_eq!(back.events, vec![TriggerEvent::Kill]);
    }

    #[test]
    fn a_new_map_only_sets_the_counters() {
        let mut w = Watcher::default();
        w.observe(&payload(Some("de_mirage"), 3, 1, 100));
        // Counter restarts with the map: nothing fires on the first push of it.
        let fresh = w.observe(&payload(Some("de_inferno"), 0, 0, 100));
        assert!(fresh.events.is_empty());
        assert!(fresh.seeded);
        assert_eq!(w.observe(&payload(Some("de_inferno"), 1, 0, 100)).events, vec![TriggerEvent::Kill]);
    }

    #[test]
    fn a_dead_player_block_and_a_returning_match_fire_nothing_at_first() {
        let mut w = Watcher::default();
        w.observe(&payload(Some("de_mirage"), 0, 0, 100));
        let menu: Payload = serde_json::from_str(r#"{"map":null}"#).unwrap();
        assert!(w.observe(&menu).events.is_empty());
        // Back in a match: the first push only sets the counters.
        assert!(w.observe(&payload(Some("de_mirage"), 1, 0, 100)).events.is_empty());
        assert_eq!(w.observe(&payload(Some("de_mirage"), 2, 0, 100)).events, vec![TriggerEvent::Kill]);
    }

    #[test]
    fn the_cfg_keeps_quoted_keys_clean() {
        let text = cfg_text(3000);
        for key in ["provider", "player_id", "player_state", "player_weapons", "player_match_stats", "map", "round"] {
            assert!(text.contains(&format!("\"{key}\"")), "missing {key}");
            assert!(!text.contains(&format!("{key} ")), "{key} carries trailing space");
        }
        assert!(text.contains("\"uri\"          \"http://localhost:3000/\""));
        // A fast heartbeat keeps kills and the round close to the moment.
        assert!(text.contains("\"heartbeat\"    \"2.0\""));
    }

    /// A push with the state extras the marks need: round counters, weapons
    /// and the bomb.
    fn mark_payload(state: serde_json::Value, stats: serde_json::Value, round: serde_json::Value, weapons: serde_json::Value) -> Payload {
        let value = serde_json::json!({
            "provider": { "steamid": USER },
            "map": { "name": "de_mirage", "round": 0 },
            "round": round,
            "player": {
                "steamid": USER,
                "state": state,
                "weapons": weapons,
                "match_stats": stats,
            },
        });
        serde_json::from_value(value).unwrap()
    }

    fn kinds(observed: &Observed) -> Vec<EventKind> {
        observed.marks.iter().map(|(k, _)| *k).collect()
    }

    #[test]
    fn headshots_aces_mvps_and_bombs_are_marked() {
        let mut w = Watcher::default();
        w.observe(&mark_payload(
            serde_json::json!({ "health": 100, "round_kills": 0, "round_killhs": 0 }),
            serde_json::json!({ "kills": 0, "deaths": 0, "mvps": 0 }),
            serde_json::json!({ "phase": "live" }),
            serde_json::Value::Null,
        )); // seed
        // A headshot kill: both round counters go up together.
        let hs = w.observe(&mark_payload(
            serde_json::json!({ "health": 100, "round_kills": 1, "round_killhs": 1 }),
            serde_json::json!({ "kills": 1, "deaths": 0, "mvps": 0 }),
            serde_json::json!({ "phase": "live" }),
            serde_json::Value::Null,
        ));
        assert!(kinds(&hs).contains(&EventKind::Headshot));
        // The fifth kill of the round is the Ace; the rounds before are not.
        for rk in 2..=5 {
            let out = w.observe(&mark_payload(
                serde_json::json!({ "health": 100, "round_kills": rk, "round_killhs": 0 }),
                serde_json::json!({ "kills": rk, "deaths": 0, "mvps": 0 }),
                serde_json::json!({ "phase": "live" }),
                serde_json::Value::Null,
            ));
            assert_eq!(kinds(&out).contains(&EventKind::Ace), rk == 5, "round {rk}");
        }
        // An MVP award of the match.
        let mvp = w.observe(&mark_payload(
            serde_json::json!({ "health": 100, "round_kills": 0, "round_killhs": 0 }),
            serde_json::json!({ "kills": 5, "deaths": 0, "mvps": 1 }),
            serde_json::json!({ "phase": "over" }),
            serde_json::Value::Null,
        ));
        assert!(kinds(&mvp).contains(&EventKind::Mvp));
        // The bomb: planted, then exploded.
        let planted = w.observe(&mark_payload(
            serde_json::json!({ "health": 100, "round_kills": 0, "round_killhs": 0 }),
            serde_json::json!({ "kills": 5, "deaths": 0, "mvps": 1 }),
            serde_json::json!({ "phase": "live", "bomb": "planted" }),
            serde_json::Value::Null,
        ));
        assert!(kinds(&planted).contains(&EventKind::BombPlanted));
        let exploded = w.observe(&mark_payload(
            serde_json::json!({ "health": 100, "round_kills": 0, "round_killhs": 0 }),
            serde_json::json!({ "kills": 5, "deaths": 0, "mvps": 1 }),
            serde_json::json!({ "phase": "over", "bomb": "exploded" }),
            serde_json::Value::Null,
        ));
        assert!(kinds(&exploded).contains(&EventKind::BombExploded));
    }

    #[test]
    fn a_kill_with_the_awp_while_flashed_is_marked() {
        let mut w = Watcher::default();
        w.observe(&mark_payload(
            serde_json::json!({ "health": 100 }),
            serde_json::json!({ "kills": 0, "deaths": 0, "mvps": 0 }),
            serde_json::json!({ "phase": "live" }),
            serde_json::Value::Null,
        )); // seed
        let weapons = serde_json::json!({
            "weapon_0": { "name": "weapon_knife_t", "state": "holstered" },
            "weapon_1": { "name": "weapon_awp", "state": "active" },
        });
        let kill = w.observe(&mark_payload(
            serde_json::json!({ "health": 100, "flashed": 100, "smoked": 50 }),
            serde_json::json!({ "kills": 1, "deaths": 0, "mvps": 0 }),
            serde_json::json!({ "phase": "live" }),
            weapons,
        ));
        let k = kinds(&kill);
        assert!(k.contains(&EventKind::Sniper));
        assert!(k.contains(&EventKind::FlashedKill));
        assert!(k.contains(&EventKind::SmokedKill));
        // The flash level also jumped: the flash itself is a mark.
        assert!(k.contains(&EventKind::Flash));
    }

    #[test]
    fn a_kill_with_the_knife_is_marked() {
        let mut w = Watcher::default();
        w.observe(&mark_payload(
            serde_json::json!({ "health": 100 }),
            serde_json::json!({ "kills": 0, "deaths": 0, "mvps": 0 }),
            serde_json::json!({ "phase": "live" }),
            serde_json::Value::Null,
        )); // seed
        let weapons = serde_json::json!({
            "weapon_0": { "name": "weapon_knife", "state": "active" },
        });
        let kill = w.observe(&mark_payload(
            serde_json::json!({ "health": 100 }),
            serde_json::json!({ "kills": 1, "deaths": 0, "mvps": 0 }),
            serde_json::json!({ "phase": "live" }),
            weapons,
        ));
        let k = kinds(&kill);
        assert!(k.contains(&EventKind::Knife), "the knife kill is marked");
        assert!(!k.contains(&EventKind::Sniper), "a knife is not a sniper");
    }

    #[test]
    fn a_rifle_kill_is_not_a_sniper_kill_and_the_bomb_marks_while_spectating() {
        let mut w = Watcher::default();
        w.observe(&mark_payload(
            serde_json::json!({ "health": 100 }),
            serde_json::json!({ "kills": 0, "deaths": 0, "mvps": 0 }),
            serde_json::json!({ "phase": "live" }),
            serde_json::Value::Null,
        ));
        let weapons = serde_json::json!({ "weapon_0": { "name": "weapon_ak47", "state": "active" } });
        let kill = w.observe(&mark_payload(
            serde_json::json!({ "health": 100 }),
            serde_json::json!({ "kills": 1, "deaths": 0, "mvps": 0 }),
            serde_json::json!({ "phase": "live" }),
            weapons,
        ));
        assert!(!kinds(&kill).contains(&EventKind::Sniper));
        // While spectating a teammate, the bomb state still marks: it belongs
        // to the match, not the player block.
        let spectating = serde_json::json!({
            "provider": { "steamid": USER },
            "map": { "name": "de_mirage", "round": 0 },
            "round": { "phase": "live", "bomb": "planted" },
            "player": { "steamid": OTHER, "state": { "health": 100 }, "match_stats": { "kills": 9, "deaths": 0, "mvps": 0 } },
        });
        let out = w.observe(&serde_json::from_value(spectating).unwrap());
        assert!(out.died);
        assert!(kinds(&out).contains(&EventKind::BombPlanted));
        assert!(out.events.is_empty());
    }

    #[test]
    fn joining_mid_round_fires_nothing_that_already_happened() {
        // The seed already shows a headshot, two round kills and one MVP of
        // this round; the pushes after it must not fire them again.
        let mut w = Watcher::default();
        w.observe(&mark_payload(
            serde_json::json!({ "health": 100, "round_kills": 2, "round_killhs": 1 }),
            serde_json::json!({ "kills": 4, "deaths": 0, "mvps": 1 }),
            serde_json::json!({ "phase": "live" }),
            serde_json::Value::Null,
        ));
        let same = w.observe(&mark_payload(
            serde_json::json!({ "health": 100, "round_kills": 2, "round_killhs": 1 }),
            serde_json::json!({ "kills": 4, "deaths": 0, "mvps": 1 }),
            serde_json::json!({ "phase": "live" }),
            serde_json::Value::Null,
        ));
        assert!(same.marks.is_empty());
        // A new headshot after joining still marks; the round is not at five
        // yet, so no ace.
        let hs = w.observe(&mark_payload(
            serde_json::json!({ "health": 100, "round_kills": 3, "round_killhs": 2 }),
            serde_json::json!({ "kills": 5, "deaths": 0, "mvps": 1 }),
            serde_json::json!({ "phase": "live" }),
            serde_json::Value::Null,
        ));
        assert!(kinds(&hs).contains(&EventKind::Headshot));
        assert!(!kinds(&hs).contains(&EventKind::Ace));
        // The fifth kill of the round is the ace.
        let ace = w.observe(&mark_payload(
            serde_json::json!({ "health": 100, "round_kills": 5, "round_killhs": 2 }),
            serde_json::json!({ "kills": 7, "deaths": 0, "mvps": 1 }),
            serde_json::json!({ "phase": "live" }),
            serde_json::Value::Null,
        ));
        assert!(kinds(&ace).contains(&EventKind::Ace));
    }

    #[test]
    fn library_and_manifest_files_are_read() {
        let vdf = "\"libraryfolders\"\n{\n\"1\"\n{\n\"path\" \"D:\\\\SteamLibrary\"\n}\n}\n";
        assert_eq!(parse_vdf_paths(vdf), vec!["D:\\SteamLibrary".to_owned()]);
        let acf = "\"AppState\"\n{\n\"appid\" \"730\"\n\"installdir\" \"Counter-Strike Global Offensive\"\n}\n";
        assert_eq!(parse_installdir(acf).as_deref(), Some("Counter-Strike Global Offensive"));
        assert_eq!(parse_installdir("nothing here"), None);
    }

    #[test]
    fn the_timestamp_is_readable() {
        assert!(crate::triggers::now_unix() > 1_700_000_000);
    }
}