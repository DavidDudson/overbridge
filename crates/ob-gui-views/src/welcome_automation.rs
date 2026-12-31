//! The welcome's automation page: how PRs open and what merges without you, and the batch its picks save.

use ob_proto::gui::{ConfigSettings, ConfigSource};
use serde_json::{Map, Value, json};

use crate::welcome_profile::{entry, locked};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AutomationKey {
    PrOpen,
    OwnRepos,
    AutoMerge,
}

#[derive(Debug, Clone, Copy)]
enum Choices {
    OnOff,
    PrOpen,
}

impl Choices {
    const fn labels(self) -> &'static [&'static str] {
        match self {
            Self::OnOff => &["On", "Off"],
            Self::PrOpen => &["Draft", "Ready", "Ready on green"],
        }
    }

    fn values(self) -> Vec<Value> {
        match self {
            Self::OnOff => vec![json!(true), json!(false)],
            Self::PrOpen => vec![json!("draft"), json!("ready"), json!("ready-on-green")],
        }
    }
}

impl AutomationKey {
    /// In the order shown.
    pub const ALL: [Self; 3] = [Self::PrOpen, Self::OwnRepos, Self::AutoMerge];

    const fn path(self) -> &'static str {
        match self {
            Self::PrOpen => "defaults.agent.pr-open",
            Self::OwnRepos => "watch.automerge",
            Self::AutoMerge => "defaults.agent.auto-merge",
        }
    }

    const fn label(self) -> &'static str {
        match self {
            Self::PrOpen => "New PRs open",
            Self::OwnRepos => "Merge ready PRs in your own repos",
            Self::AutoMerge => "Auto-merge",
        }
    }

    const fn choices(self) -> Choices {
        match self {
            Self::PrOpen => Choices::PrOpen,
            Self::OwnRepos | Self::AutoMerge => Choices::OnOff,
        }
    }

    const fn says(self, selected: Option<usize>) -> &'static str {
        match (self, selected) {
            (Self::PrOpen, Some(0)) => "Draft: you mark it ready.",
            (Self::PrOpen, Some(1)) => "Ready: open for review at once.",
            (Self::PrOpen, Some(2)) => "Ready on green: a draft marked ready once checks pass.",
            (Self::PrOpen, _) => "The state a new pull request opens in.",
            (Self::OwnRepos, _) => {
                "Workspace PRs that are not drafts, pass checks and have no open review."
            }
            (Self::AutoMerge, _) => {
                "Every PR you authored, also ones overbridge did not open, where the repo allows it."
            }
        }
    }
}

/// Positions in `Choices::labels` and `Choices::values`.
const ON: usize = 0;
const READY_ON_GREEN: usize = 2;

/// The choice picked on each control; none leaves what is held.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AutomationPicks([Option<usize>; 3]);

impl AutomationPicks {
    #[must_use]
    pub const fn with(self, key: AutomationKey, choice: usize) -> Self {
        let [open, own, auto] = self.0;
        let picked = Some(choice);

        Self(match key {
            AutomationKey::PrOpen => [picked, own, auto],
            AutomationKey::OwnRepos => [open, picked, auto],
            AutomationKey::AutoMerge => [open, own, picked],
        })
    }

    const fn get(self, key: AutomationKey) -> Option<usize> {
        let [open, own, auto] = self.0;
        match key {
            AutomationKey::PrOpen => open,
            AutomationKey::OwnRepos => own,
            AutomationKey::AutoMerge => auto,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutomationRow {
    pub key: AutomationKey,
    pub label: &'static str,
    pub says: &'static str,
    pub choices: &'static [&'static str],
    pub selected: Option<usize>,
    /// What keeps the value, so the control takes no press.
    pub locked: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutomationView {
    pub rows: Vec<AutomationRow>,
    /// What merges with no step from the user, under the values shown.
    pub merges: Vec<&'static str>,
}

/// The index of the value the settings hold, and what locks it.
fn held(settings: &ConfigSettings, key: AutomationKey) -> (Option<usize>, Option<String>) {
    let Some(setting) = entry(settings, key.path()) else {
        return (None, None);
    };
    let index = serde_json::from_str::<Value>(&setting.value)
        .ok()
        .and_then(|value| key.choices().values().iter().position(|one| *one == value));
    let by = locked(setting).then(|| match (setting.source, setting.line) {
        (ConfigSource::Env, _) => "Locked by the environment".to_owned(),
        (_, Some(line)) => format!("Locked by config.yml:{line}"),
        (_, None) => "Locked by config.yml".to_owned(),
    });

    (index, by)
}

const READY_ON_GREEN_MERGES: &str = "A ready-on-green draft is marked ready once checks pass, then treated as above. Needs the PR watch on; a repo or owner setting can differ.";

fn merges(rows: &[AutomationRow]) -> Vec<&'static str> {
    let selected = |key| {
        rows.iter()
            .find(|row| row.key == key)
            .and_then(|row| row.selected)
    };
    let own = selected(AutomationKey::OwnRepos) == Some(ON);
    let auto = selected(AutomationKey::AutoMerge) == Some(ON);
    if !own && !auto {
        return vec!["Nothing by default: you merge every PR. A repo or owner setting can differ."];
    }
    let drafts = if selected(AutomationKey::PrOpen) == Some(READY_ON_GREEN) {
        READY_ON_GREEN_MERGES
    } else {
        "Drafts wait for you. Needs the PR watch on; a repo or owner setting can differ."
    };

    [
        own.then_some(
            "A PR from a workspace in your own repo, once it is ready, green and has no open review thread, requested change or bot review in progress.",
        ),
        auto.then_some(
            "Any non-draft PR you authored in a repo that allows auto-merge, once the repo's requirements pass. One already ready to merge when seen is not armed, so it waits for you.",
        ),
        Some(drafts),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// The controls to draw: each shows its pick, else what is held.
#[must_use]
pub fn automation_view(settings: &ConfigSettings, picks: AutomationPicks) -> AutomationView {
    let rows: Vec<AutomationRow> = AutomationKey::ALL
        .into_iter()
        .map(|key| {
            let (held, locked) = held(settings, key);
            let selected = picks.get(key).filter(|_| locked.is_none()).or(held);

            AutomationRow {
                key,
                label: key.label(),
                says: key.says(selected),
                choices: key.choices().labels(),
                selected,
                locked,
            }
        })
        .collect();

    AutomationView {
        merges: merges(&rows),
        rows,
    }
}

/// The batch `settings-save` takes: only the picks that change an unlocked value.
#[must_use]
pub fn automation_changes(settings: &ConfigSettings, picks: AutomationPicks) -> Option<Value> {
    let changes: Vec<Value> = AutomationKey::ALL
        .into_iter()
        .filter_map(|key| {
            let (_, locked) = held(settings, key);
            let pick = picks
                .get(key)
                // the read can predate an earlier page's save, so a pick is never dropped as unchanged
                .filter(|_| locked.is_none())?;
            let value = key.choices().values().into_iter().nth(pick)?;
            let change: Map<String, Value> = [("key", json!(key.path())), ("value", value)]
                .into_iter()
                .map(|(name, held)| (name.to_owned(), held))
                .collect();

            Some(change.into())
        })
        .collect();

    (!changes.is_empty()).then_some(Value::Array(changes))
}

#[cfg(test)]
mod tests {
    use ob_proto::gui::ConfigSetting;
    use pretty_assertions::assert_eq;

    use super::*;

    fn set(key: &str, value: &str, line: Option<u32>) -> ConfigSetting {
        ConfigSetting {
            key: key.to_owned(),
            value: value.to_owned(),
            source: line.map_or(ConfigSource::Default, |_| ConfigSource::Config),
            line,
            per_repo: true,
            restart: false,
        }
    }

    /// Draft PRs, own repos merged, and auto-merge off in `config.yml`.
    fn settings() -> ConfigSettings {
        ConfigSettings {
            settings: vec![
                set("defaults.agent.pr-open", "\"draft\"", None),
                set("watch.automerge", "true", None),
                set("defaults.agent.auto-merge", "false", Some(12)),
            ],
            ..ConfigSettings::default()
        }
    }

    #[test]
    fn every_unlocked_pick_is_saved_even_one_the_read_already_holds() {
        let picks = AutomationPicks::default()
            .with(AutomationKey::PrOpen, 2)
            .with(AutomationKey::OwnRepos, 0)
            .with(AutomationKey::AutoMerge, 0);
        let both = concat!(
            r#"[{"key":"defaults.agent.pr-open","value":"ready-on-green"},"#,
            r#"{"key":"watch.automerge","value":true}]"#
        );

        assert_eq!(
            (
                automation_changes(&settings(), picks).map(|batch| batch.to_string()),
                automation_changes(&settings(), AutomationPicks::default()),
            ),
            (Some(both.to_owned()), None)
        );
    }

    #[test]
    fn a_locked_control_shows_what_is_held_and_says_where() {
        let view = automation_view(
            &settings(),
            AutomationPicks::default().with(AutomationKey::AutoMerge, 0),
        );

        assert_eq!(
            view.rows
                .iter()
                .map(|row| (row.selected, row.locked.as_deref()))
                .collect::<Vec<_>>(),
            [
                (Some(0), None),
                (Some(0), None),
                (Some(1), Some("Locked by config.yml:12"))
            ]
        );
    }

    #[test]
    fn what_merges_follows_the_picks_before_they_are_saved() {
        let merged = |own, open| {
            let picks = AutomationPicks::default()
                .with(AutomationKey::OwnRepos, own)
                .with(AutomationKey::PrOpen, open);
            automation_view(&settings(), picks).merges
        };

        assert_eq!(
            merged(1, 0),
            ["Nothing by default: you merge every PR. A repo or owner setting can differ."]
        );
        assert_eq!(merged(0, 2).last(), Some(&READY_ON_GREEN_MERGES));
    }
}
