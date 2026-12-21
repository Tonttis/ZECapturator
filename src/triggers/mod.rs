//! In-game triggers: what is worth a clip while a game runs. Two sources feed
//! it: the game itself (Game State Integration, which Valve titles push to us)
//! and sound markers we hear in the audio that is already being captured.
//! Nothing here touches the game.

pub mod engine;
pub mod gsi;
pub mod markers;
pub mod mic;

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

/// The name a string of kills gets, the way players say it: one kill, then
/// 2K, 3K, 4K, and Ace for the whole enemy team.
pub fn multikill_name(kills: usize) -> &'static str {
    match kills {
        1 => "Kill",
        2 => "2K",
        3 => "3K",
        4 => "4K",
        n if n >= 5 => "Ace",
        _ => "",
    }
}

/// Unix seconds now, for the cooldown and the marker files.
pub fn now_unix() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kills_are_named_the_way_players_say() {
        assert_eq!(multikill_name(1), "Kill");
        assert_eq!(multikill_name(2), "2K");
        assert_eq!(multikill_name(3), "3K");
        assert_eq!(multikill_name(4), "4K");
        assert_eq!(multikill_name(5), "Ace");
        assert_eq!(multikill_name(7), "Ace");
        assert_eq!(multikill_name(0), "");
    }
}