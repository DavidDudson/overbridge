//! Which listed rows the user has silenced (`isSilenced` of `src/silence.ts`): a silenced row is left out of the tab badges.

use ob_gh::parse_utc;
use serde_json::Value;

/// When a row's silence started.
enum Since {
    /// A team review with no first sighting: any mention lifts it.
    Start,
    At(u64),
    /// A time that does not read keeps the silence whatever is mentioned.
    Unreadable,
}

/// The silence store and the mention cache, as the files hold them.
#[derive(Debug, Clone, Default)]
pub struct Silence {
    store: Value,
    mentions: Value,
}

impl Silence {
    /// `silenced.json` and `mentions.json`; a file that does not read silences nothing.
    #[must_use]
    pub const fn new(store: Value, mentions: Value) -> Self {
        Self { store, mentions }
    }

    /// When the row's silence started: the user's toggle, or for a team review its first sighting; none when it is not silenced.
    fn since(&self, row: &Value, url: &str) -> Option<Since> {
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

        if row.get("group").and_then(Value::as_str) != Some("team") {
            return None;
        }

        Some(
            row.get("seenAt")
                .and_then(Value::as_str)
                .map_or(Since::Start, |seen| {
                    parse_utc(seen).map_or(Since::Unreadable, Since::At)
                }),
        )
    }

    /// Whether the row is silenced now: silenced, with no mention of the user since.
    #[must_use]
    pub fn is_silenced(&self, row: &Value) -> bool {
        let Some(url) = row.get("url").and_then(Value::as_str) else {
            return false;
        };
        let Some(since) = self.since(row, url) else {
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
