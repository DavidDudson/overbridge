//! The welcome's review and approval page: a control per key, and the batch the changed ones save.

use std::collections::BTreeMap;

use ob_proto::gui::{ConfigSetting, ConfigSettings};
use serde_json::{Map, Value, json};

use crate::welcome_profile::{LOCAL_REVIEW, entry, locked, locked_by};

/// A segment and what it saves; null removes the app-saved value.
type Segment = (&'static str, fn() -> Value);

struct Row {
    key: &'static str,
    label: &'static str,
    detail: &'static str,
    segments: &'static [Segment],
}

const ON_OFF: &[Segment] = &[("On", || json!(true)), ("Off", || json!(false))];

const fn row(
    key: &'static str,
    label: &'static str,
    detail: &'static str,
    segments: &'static [Segment],
) -> Row {
    Row {
        key,
        label,
        detail,
        segments,
    }
}

const ROWS: [Row; 6] = [
    row(
        LOCAL_REVIEW,
        "Local review",
        "Finished work waits for you before it ships.",
        &[
            ("On", || json!(true)),
            ("By repo role", || Value::Null),
            ("Off", || json!(false)),
        ],
    ),
    row(
        "defaults.agent.approvals.comments",
        "Approve code comments",
        "The agent proposes comments instead of adding them.",
        ON_OFF,
    ),
    row(
        "defaults.agent.approvals.agent-files",
        "Approve agent files",
        "CLAUDE.md, AGENTS.md, skills.",
        ON_OFF,
    ),
    row(
        "defaults.agent.approvals.readmes",
        "Approve READMEs and changelogs",
        "",
        ON_OFF,
    ),
    row(
        "defaults.agent.approvals.docs",
        "Approve docs",
        "docs/ and other markdown.",
        ON_OFF,
    ),
    row(
        "defaults.loop.approve",
        "Plan approval",
        "Whether the agent waits for you before building.",
        &[("Ask me", || json!("ask")), ("Automatic", || json!("auto"))],
    ),
];

/// The segments pressed and not yet saved, by key.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReviewPicks(BTreeMap<&'static str, usize>);

impl ReviewPicks {
    #[must_use]
    pub fn with(mut self, key: &'static str, segment: usize) -> Self {
        self.0.insert(key, segment);
        self
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewLine {
    pub key: &'static str,
    pub label: &'static str,
    pub detail: &'static str,
    pub segments: Vec<&'static str>,
    /// The number of segments when the value held is none of them.
    pub selected: usize,
    /// Who keeps the value, when it cannot be changed here.
    pub locked: Option<String>,
}

/// The segment holding the value the report gives.
fn held_at(row: &Row, held: &ConfigSetting) -> Option<usize> {
    let value: Value = serde_json::from_str(&held.value).ok()?;

    row.segments.iter().position(|(_, saves)| saves() == value)
}

/// The rows the report has a key for.
fn reported(settings: &ConfigSettings) -> impl Iterator<Item = (&'static Row, &ConfigSetting)> {
    ROWS.iter()
        .filter_map(|row| Some((row, entry(settings, row.key)?)))
}

#[must_use]
pub fn review_view(settings: &ConfigSettings, picks: &ReviewPicks) -> Vec<ReviewLine> {
    reported(settings)
        .map(|(row, held)| {
            let kept = locked(held);
            let picked = picks.0.get(row.key).copied().filter(|_| !kept);

            ReviewLine {
                key: row.key,
                label: row.label,
                detail: row.detail,
                segments: row.segments.iter().map(|(label, _)| *label).collect(),
                selected: picked
                    .or_else(|| held_at(row, held))
                    .unwrap_or(row.segments.len()),
                locked: kept.then(|| format!("Locked by {}", locked_by(held))),
            }
        })
        .collect()
}

/// The batch `settings-save` takes for the segments that differ from what is held; none when none does.
#[must_use]
pub fn review_changes(settings: &ConfigSettings, picks: &ReviewPicks) -> Option<Value> {
    let changes: Vec<Value> = reported(settings)
        .filter(|(_, held)| !locked(held))
        .filter_map(|(row, held)| {
            let at = *picks.0.get(row.key)?;
            let (_, saves) = row.segments.get(at)?;
            let value = Some(saves()).filter(|value| !value.is_null());

            (held_at(row, held) != Some(at)).then(|| {
                std::iter::once(("key", json!(row.key)))
                    .chain(value.map(|value| ("value", value)))
                    .map(|(name, held)| (name.to_owned(), held))
                    .collect::<Map<_, _>>()
                    .into()
            })
        })
        .collect();

    (!changes.is_empty()).then_some(Value::Array(changes))
}

#[cfg(test)]
mod tests {
    use ob_proto::gui::ConfigSource;
    use pretty_assertions::assert_eq;

    use super::*;

    fn set(key: &str, value: &str, source: ConfigSource, line: Option<u32>) -> ConfigSetting {
        ConfigSetting {
            key: key.to_owned(),
            value: value.to_owned(),
            source,
            line,
            per_repo: true,
            restart: false,
        }
    }

    /// Every key at its default, as the report gives it.
    fn defaults() -> Vec<ConfigSetting> {
        [
            (LOCAL_REVIEW, "null"),
            ("defaults.agent.approvals.comments", "true"),
            ("defaults.agent.approvals.agent-files", "false"),
            ("defaults.agent.approvals.readmes", "false"),
            ("defaults.agent.approvals.docs", "false"),
            ("defaults.loop.approve", "\"ask\""),
        ]
        .map(|(key, value)| set(key, value, ConfigSource::Default, None))
        .into()
    }

    fn holding(settings: Vec<ConfigSetting>) -> ConfigSettings {
        ConfigSettings {
            settings,
            ..ConfigSettings::default()
        }
    }

    fn selected(settings: &ConfigSettings, picks: &ReviewPicks) -> Vec<usize> {
        review_view(settings, picks)
            .iter()
            .map(|line| line.selected)
            .collect()
    }

    #[test]
    fn each_control_shows_the_value_held_until_one_is_pressed() {
        let held = holding(defaults());
        let picks = ReviewPicks::default().with("defaults.loop.approve", 1);

        assert_eq!(
            (
                selected(&held, &ReviewPicks::default()),
                selected(&held, &picks)
            ),
            (vec![1, 0, 1, 1, 1, 0], vec![1, 0, 1, 1, 1, 1])
        );
    }

    #[test]
    fn only_a_segment_that_differs_is_saved_and_by_repo_role_resets() {
        let mut settings = defaults();
        settings[0] = set(LOCAL_REVIEW, "true", ConfigSource::App, None);
        let held = holding(settings);
        let picks = ReviewPicks::default()
            .with(LOCAL_REVIEW, 1)
            .with("defaults.agent.approvals.comments", 0)
            .with("defaults.agent.approvals.docs", 0);

        assert_eq!(
            review_changes(&held, &picks).map(|batch| batch.to_string()),
            Some(
                concat!(
                    r#"[{"key":"defaults.agent.local-review"},"#,
                    r#"{"key":"defaults.agent.approvals.docs","value":true}]"#
                )
                .to_owned()
            )
        );
    }

    #[test]
    fn a_key_config_sets_is_shown_locked_and_never_saved() {
        let mut settings = defaults();
        settings.push(set(
            "watch.local-review",
            "true",
            ConfigSource::Config,
            Some(3),
        ));
        let held = holding(settings);
        let picks = ReviewPicks::default().with(LOCAL_REVIEW, 2);
        let first = review_view(&held, &picks).into_iter().next();

        assert_eq!(
            (
                first.map(|line| (line.selected, line.locked)),
                review_changes(&held, &picks)
            ),
            (Some((0, Some("Locked by config.yml".to_owned()))), None)
        );
    }
}
