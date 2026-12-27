//! A silenced row is left out of the tab badges.

use ob_time::parse_utc;
use serde::Deserialize;
use serde_json::Value;

enum Since {
    /// Team review with no first sighting: any mention lifts it.
    Start,
    At(u64),
    /// An unreadable time keeps the silence.
    Unreadable,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct Silence {
    #[serde(default)]
    store: Value,
    #[serde(default)]
    mentions: Value,
}

impl Silence {
    /// `silenced.json` and `mentions.json`; an unreadable file silences nothing.
    #[must_use]
    pub const fn new(store: Value, mentions: Value) -> Self {
        Self { store, mentions }
    }

    /// The toggle time, or a team review's first sighting; none when not silenced.
    fn since(&self, url: &str, team: bool, seen_at: Option<&str>) -> Option<Since> {
        let entry = self.store.get("items").and_then(|items| items.get(url));
        let listed = entry.and_then(|found| {
            let state = found.get("state").and_then(Value::as_str)?;
            let at = found.get("at").and_then(Value::as_str)?;

            ["silenced", "unsilenced"]
                .contains(&state)
                .then_some((state, at))
        });

        if let Some((state, at)) = listed {
            return (state == "silenced")
                .then(|| parse_utc(at).map_or(Since::Unreadable, Since::At));
        }

        if !team {
            return None;
        }

        Some(seen_at.map_or(Since::Start, |seen| {
            parse_utc(seen).map_or(Since::Unreadable, Since::At)
        }))
    }

    /// Silenced with no mention of the user since.
    #[must_use]
    pub fn is_silenced(&self, row: &Value) -> bool {
        let text = |key: &str| row.get(key).and_then(Value::as_str);

        text("url")
            .is_some_and(|url| self.silences(url, text("group") == Some("team"), text("seenAt")))
    }

    #[must_use]
    pub fn silences(&self, url: &str, team: bool, seen_at: Option<&str>) -> bool {
        let Some(since) = self.since(url, team, seen_at) else {
            return false;
        };
        let mentioned = self
            .mentions
            .get("mentions")
            .and_then(|all| all.get(url))
            .and_then(Value::as_str);
        let Some(mentioned) = mentioned else {
            return true;
        };
        let at = parse_utc(mentioned);

        match since {
            Since::Start => at.is_none(),
            Since::At(started) => at.is_none_or(|found| found <= started),
            Since::Unreadable => true,
        }
    }
}
