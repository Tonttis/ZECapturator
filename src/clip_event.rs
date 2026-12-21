//! What happened inside a clip, for the player's timeline: a kill, a death or
//! a flash, with its time in the clip. Stored in the library and in the clip
//! file's own tag, so the marks survive moves and reinstalls.
//!
//! The kind travels as a word, never as an enum on disk: a clip written by a
//! newer build with a kind this one does not know still reads, and the unknown
//! marks are simply skipped.

use serde::{Deserialize, Serialize};

/// What kind of thing a mark is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EventKind {
    Kill,
    Death,
    /// A flashbang hit the player.
    Flash,
    /// A kill that was a headshot.
    Headshot,
    /// The player was given the MVP of the round.
    Mvp,
    /// The fifth kill of one round.
    Ace,
    /// A kill made with a sniper rifle in hand.
    Sniper,
    /// A kill made with the knife.
    Knife,
    /// A kill made with a sniper rifle while unscoped.
    NoScope,
    /// A kill made while the player was flashed.
    FlashedKill,
    /// A kill made while the player was inside a smoke.
    SmokedKill,
    /// A kill made through a smoke: the shot crossed the smoke on its way.
    ThruSmoke,
    /// A kill made through a wall.
    Wallbang,
    /// A kill made while the player was in the air.
    Jumpshot,
    /// The bomb was planted.
    BombPlanted,
    /// The bomb exploded.
    BombExploded,
}

impl EventKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Kill => "kill",
            Self::Death => "death",
            Self::Flash => "flash",
            Self::Headshot => "headshot",
            Self::Mvp => "mvp",
            Self::Ace => "ace",
            Self::Sniper => "sniper",
            Self::Knife => "knife",
            Self::NoScope => "noscope",
            Self::FlashedKill => "flashed_kill",
            Self::SmokedKill => "smoked_kill",
            Self::ThruSmoke => "thru_smoke",
            Self::Wallbang => "wallbang",
            Self::Jumpshot => "jumpshot",
            Self::BombPlanted => "bomb_planted",
            Self::BombExploded => "bomb_exploded",
        }
    }

    pub fn from_str(s: &str) -> Option<Self> {
        match s {
            "kill" => Some(Self::Kill),
            "death" => Some(Self::Death),
            "flash" => Some(Self::Flash),
            "headshot" => Some(Self::Headshot),
            "mvp" => Some(Self::Mvp),
            "ace" => Some(Self::Ace),
            "sniper" => Some(Self::Sniper),
            "knife" => Some(Self::Knife),
            "noscope" => Some(Self::NoScope),
            "flashed_kill" => Some(Self::FlashedKill),
            "smoked_kill" => Some(Self::SmokedKill),
            "thru_smoke" => Some(Self::ThruSmoke),
            "wallbang" => Some(Self::Wallbang),
            "jumpshot" => Some(Self::Jumpshot),
            "bomb_planted" => Some(Self::BombPlanted),
            "bomb_exploded" => Some(Self::BombExploded),
            _ => None,
        }
    }

    /// Whether this kind is a kill the player made: the moments a clip's own
    /// kill reading is worth a look at.
    pub fn is_kill(self) -> bool {
        matches!(self, Self::Kill | Self::Headshot | Self::Sniper | Self::Knife | Self::FlashedKill | Self::SmokedKill)
    }
}

/// One moment in a clip: what happened, and how long into the clip.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClipEvent {
    /// "kill", "death" or "flash"; a kind this build does not know stays as
    /// written and is skipped by the player.
    pub kind: String,
    /// Milliseconds from the start of the clip.
    pub at_ms: u32,
}

impl ClipEvent {
    pub fn new(kind: EventKind, at_ms: u32) -> Self {
        Self { kind: kind.as_str().to_owned(), at_ms }
    }

    /// The kind, when this build knows it.
    pub fn kind(&self) -> Option<EventKind> {
        EventKind::from_str(&self.kind)
    }
}

/// Reads stored events (`[{"kind":"kill","at_ms":1200}]`); anything that
/// cannot be read, or a kind this build does not know, is left out.
pub fn parse(text: &str) -> Vec<ClipEvent> {
    serde_json::from_str::<Vec<serde_json::Value>>(text)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|v| {
            let kind = v.get("kind")?.as_str()?.to_owned();
            EventKind::from_str(&kind)?;
            let at_ms = u32::try_from(v.get("at_ms")?.as_u64()?).ok()?;
            Some(ClipEvent { kind, at_ms })
        })
        .collect()
}

/// Writes events for storage; an empty list becomes empty text.
pub fn to_text(events: &[ClipEvent]) -> String {
    if events.is_empty() {
        return String::new();
    }
    serde_json::to_string(events).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn events_round_trip_and_unknown_kinds_are_skipped() {
        let events = vec![ClipEvent::new(EventKind::Kill, 1200), ClipEvent::new(EventKind::Flash, 9_000)];
        let text = to_text(&events);
        assert_eq!(parse(&text), events);
        // A kind this build does not know (a blind kill needs the demo) is
        // left out; the rest stay.
        let with_unknown = r#"[{"kind":"kill","at_ms":5},{"kind":"blind_kill","at_ms":9},{"kind":"death","at_ms":2}]"#;
        assert_eq!(parse(with_unknown), vec![ClipEvent::new(EventKind::Kill, 5), ClipEvent::new(EventKind::Death, 2)]);
        // The kill-feed kinds travel as words too.
        let with_specials = r#"[{"kind":"wallbang","at_ms":9},{"kind":"thru_smoke","at_ms":3},{"kind":"jumpshot","at_ms":7}]"#;
        assert_eq!(
            parse(with_specials),
            vec![
                ClipEvent::new(EventKind::Wallbang, 9),
                ClipEvent::new(EventKind::ThruSmoke, 3),
                ClipEvent::new(EventKind::Jumpshot, 7),
            ]
        );
        // Damage never breaks a clip.
        assert!(parse("not json").is_empty());
        assert!(parse("[{}]").is_empty());
        assert!(to_text(&[]).is_empty());
    }
}