//! In-game triggers: what is worth a clip while a game runs, and how often
//! that may fire. Two sources feed it: the game itself (Game State
//! Integration, which Valve titles push to us) and sound markers we hear in
//! the audio that is already being captured. Nothing here touches the game.

pub mod engine;
pub mod gsi;
pub mod markers;

use std::collections::HashMap;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

/// The port the Game State Integration listener waits on.
pub const GSI_PORT: u16 = 3000;
/// The name of the game whose pushes the listener reads.
pub const CS2_GAME: &str = "Counter-Strike 2";

/// What happened in the game that may be worth a clip.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TriggerEvent {
    Kill,
    Death,
}

impl TriggerEvent {
    pub fn label(self) -> &'static str {
        match self {
            Self::Kill => "Kill",
            Self::Death => "Death",
        }
    }
}

/// One game's trigger settings: presence in the list is the switch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TriggerRule {
    pub game: String,
    pub kill: bool,
    pub death: bool,
}

/// How often a trigger may fire: one clip per event, and at most one per
/// cooldown per game.
#[derive(Debug, Clone, Default)]
pub struct TriggerGate {
    cooldown_secs: i64,
    last: HashMap<String, i64>,
}

impl TriggerGate {
    pub fn new(cooldown_secs: u32) -> Self {
        Self { cooldown_secs: i64::from(cooldown_secs), last: HashMap::new() }
    }

    /// `true` when the event may fire now, and marks the time when it did.
    pub fn allow(&mut self, game: &str, now: i64) -> bool {
        let last = self.last.get(game).copied();
        if last.is_some_and(|t| now - t < self.cooldown_secs) {
            return false;
        }
        self.last.insert(game.to_owned(), now);
        true
    }

    /// For tests: forget when things last fired.
    pub fn reset(&mut self) {
        self.last.clear();
    }
}

/// Unix seconds now, for the gate and the marker files.
pub fn now_unix() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_gate_lets_one_then_waits() {
        let mut gate = TriggerGate::new(20);
        assert!(gate.allow("cs", 100));
        assert!(!gate.allow("cs", 110));
        assert!(!gate.allow("cs", 119));
        assert!(gate.allow("cs", 120));
        // Other games have their own turn.
        assert!(gate.allow("lol", 121));
    }
}