//! Game State Integration: Valve titles push game state to a local listener as
//! JSON. The payload carries the player's own counters — match kills and
//! deaths, health — so a kill is a counter going up between two pushes, and
//! nothing is read from the game. The listener answers every push with 200 and
//! drops what it cannot use.

use std::path::{Path, PathBuf};

use serde::Deserialize;

use super::TriggerEvent;

/// The parts of a push that matter here. Everything else in the payload is
/// ignored.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Payload {
    #[serde(default)]
    pub provider: Option<ProviderNode>,
    #[serde(default)]
    pub map: Option<MapNode>,
    #[serde(default)]
    pub player: Option<PlayerNode>,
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
    #[serde(default, rename = "match_stats")]
    pub match_stats: MatchStatsNode,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct StateNode {
    #[serde(default)]
    pub health: i32,
    /// How blinded the player is, 0-255. It jumps when a flashbang hits and
    /// then decays, so a jump up between two pushes is a new flash.
    #[serde(default)]
    pub flashed: i32,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct MatchStatsNode {
    #[serde(default)]
    pub kills: i32,
    #[serde(default)]
    pub deaths: i32,
}

/// Turns pushes into events. The first push of a session and the first of a
/// new map only set the counters, so joining mid-match or after a map change
/// never fires.
#[derive(Debug, Clone, Default)]
pub struct Watcher {
    seen: usize,
    last_map: Option<String>,
    round: Option<i32>,
    last_kills: i32,
    last_deaths: i32,
    last_health: i32,
    last_flashed: i32,
    /// Whether the last push showed a spectated teammate instead of the user.
    spectating: bool,
}

/// How much the flash level must jump between two pushes for it to be a new
/// flashbang hit; small changes are the level decaying or a graze.
const FLASH_RISE: i32 = 16;

/// What one push gave: the clip events, and the signals that tell the recorder
/// a batch of kills is over — the round went on, the player died, or the map
/// changed. The signals come from the state itself, so they arrive even when
/// the death rule is off.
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
    /// Unix seconds of the pushes where the player got flashed.
    pub flashes: Vec<i64>,
}

impl Watcher {
    pub fn observe(&mut self, payload: &Payload) -> Observed {
        let map = payload.map.as_ref().map(|m| m.name.clone());
        let seed = self.seen == 0 || map != self.last_map;
        self.last_map = map;
        // The round counter lives in the map section: rounds already finished,
        // going up as soon as a round ends. A push without a map keeps the last
        // known one; the round ends only when the game says a different one.
        let round = payload.map.as_ref().map(|m| m.round);
        let round_over = !seed && self.round.is_some() && round.is_some() && round != self.round;
        if round.is_some() {
            self.round = round;
        }
        self.seen += 1;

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
            // back next round.
            return Observed { events: Vec::new(), round_over, died: just_died, seeded: seed, flashes: Vec::new() };
        }

        let Some(player) = &payload.player else {
            return Observed { events: Vec::new(), round_over, died: false, seeded: seed, flashes: Vec::new() };
        };
        let (kills, deaths, health) =
            (player.match_stats.kills, player.match_stats.deaths, player.state.health);

        let mut events = Vec::new();
        let mut died = just_died;
        if !seed {
            // A push can carry several kills at once; each one counts.
            while self.last_kills < kills {
                events.push(TriggerEvent::Kill);
                self.last_kills += 1;
            }
            if deaths > self.last_deaths || (self.last_health > 0 && health == 0) {
                events.push(TriggerEvent::Death);
                died = true;
            }
        }
        // The flash level jumps when a flashbang hits and decays after; a jump
        // up between two pushes is a new flash, not the decay.
        let mut flashes = Vec::new();
        if !seed && player.state.flashed > self.last_flashed + FLASH_RISE {
            flashes.push(super::now_unix());
        }
        self.last_kills = kills;
        self.last_deaths = deaths;
        self.last_health = health;
        self.last_flashed = player.state.flashed;
        Observed { events, round_over, died, seeded: seed, flashes }
    }

    /// The round of the last push, when the game said one.
    pub fn round(&self) -> Option<i32> {
        self.round
    }

    /// The map of the last push, when the game said one.
    pub fn map(&self) -> Option<String> {
        self.last_map.clone()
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
    // can be told apart from the user's own.
    for key in ["provider", "player_id", "player_state", "player_match_stats", "map"] {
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
        for key in ["provider", "player_id", "player_state", "player_match_stats", "map"] {
            assert!(text.contains(&format!("\"{key}\"")), "missing {key}");
            assert!(!text.contains(&format!("{key} ")), "{key} carries trailing space");
        }
        assert!(text.contains("\"uri\"          \"http://localhost:3000/\""));
        // A fast heartbeat keeps kills and the round close to the moment.
        assert!(text.contains("\"heartbeat\"    \"2.0\""));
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