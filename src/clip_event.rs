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
    Flash,
}

impl EventKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Kill => "kill",
            Self::Death => "death",
            Self::Flash => "flash",
        }
    }

    pub fn from_str(s: &str) -> Option<Self> {
        match s {
            "kill" => Some(Self::Kill),
            "death" => Some(Self::Death),
            "flash" => Some(Self::Flash),
            _ => None,
        }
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
        // A kind this build does not know is left out; the rest stay.
        let with_unknown = r#"[{"kind":"kill","at_ms":5},{"kind":"headshot","at_ms":9},{"kind":"death","at_ms":2}]"#;
        assert_eq!(parse(with_unknown), vec![ClipEvent::new(EventKind::Kill, 5), ClipEvent::new(EventKind::Death, 2)]);
        // Damage never breaks a clip.
        assert!(parse("not json").is_empty());
        assert!(parse("[{}]").is_empty());
        assert!(to_text(&[]).is_empty());
    }
}