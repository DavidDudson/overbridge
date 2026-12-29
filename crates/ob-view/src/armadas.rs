//! The `armadas` view, and which armada each workspace belongs to.

use std::collections::BTreeMap;

use ob_proto::gui::{
    Armada, ArmadaItem, ArmadaMode, ArmadaStatus, Armadas, RowArmada, UnreadableArmada,
};
use serde::Deserialize;

/// What is read of `<meta>/armada/<name>.json`; `ob_armada::Armada` owns the shape.
#[derive(Debug, Clone, Deserialize)]
pub struct Stored {
    name: String,
    #[serde(default = "by_merge")]
    mode: ArmadaMode,
    #[serde(default)]
    paused: bool,
    #[serde(default)]
    focus: Option<String>,
    #[serde(default)]
    at_once: Option<u32>,
    #[serde(default)]
    priority: Option<u32>,
    #[serde(default)]
    items: Vec<StoredItem>,
}

#[derive(Debug, Clone, Deserialize)]
struct StoredItem {
    repo: String,
    id: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    after: Vec<String>,
    #[serde(default = "pending")]
    status: ArmadaStatus,
    #[serde(default)]
    held: bool,
    #[serde(default)]
    waiting: bool,
    #[serde(default)]
    why: Option<String>,
    #[serde(default)]
    workspace: Option<String>,
    #[serde(default)]
    pr: Option<u64>,
}

const fn by_merge() -> ArmadaMode {
    ArmadaMode::Merge
}

const fn pending() -> ArmadaStatus {
    ArmadaStatus::Pending
}

impl StoredItem {
    fn key(&self) -> String {
        format!("{}#{}", self.repo, self.id)
    }

    const fn landed(&self) -> bool {
        matches!(self.status, ArmadaStatus::Merged | ArmadaStatus::Dropped)
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct Input {
    #[serde(default)]
    pub armadas: Vec<Stored>,
    /// `owner/name` of each registered repo that is on GitHub.
    #[serde(default)]
    pub slugs: BTreeMap<String, String>,
    /// The armada files that did not parse, by name, with why.
    #[serde(default)]
    pub unreadable: BTreeMap<String, String>,
}

fn item(stored: StoredItem, slugs: &BTreeMap<String, String>) -> ArmadaItem {
    let landed = stored.landed();
    let pr_url = stored
        .pr
        .zip(slugs.get(&stored.repo))
        .map(|(pr, slug)| format!("https://github.com/{slug}/pull/{pr}"));

    ArmadaItem {
        key: stored.key(),
        repo: stored.repo,
        id: stored.id,
        title: stored.title,
        after: stored.after,
        status: stored.status,
        held: stored.held && !landed,
        waiting: stored.waiting && !landed,
        reason: stored.why,
        workspace: stored.workspace,
        pr: stored.pr,
        pr_url,
    }
}

#[must_use]
pub fn armadas(input: Input) -> Armadas {
    let slugs = input.slugs;

    Armadas {
        unreadable: input
            .unreadable
            .into_iter()
            .map(|(name, error)| UnreadableArmada { name, error })
            .collect(),
        armadas: input
            .armadas
            .into_iter()
            .map(|stored| Armada {
                name: stored.name,
                mode: stored.mode,
                paused: stored.paused,
                focus: stored.focus,
                at_once: stored.at_once,
                priority: stored.priority,
                items: stored
                    .items
                    .into_iter()
                    .map(|stored| item(stored, &slugs))
                    .collect(),
            })
            .collect(),
    }
}

/// By workspace: its unfinished item, else its landed one; the first armada wins a tie.
#[must_use]
pub fn membership(armadas: &[Stored]) -> BTreeMap<&str, RowArmada> {
    let mut found: Vec<_> = armadas
        .iter()
        .flat_map(|armada| armada.items.iter().map(move |item| (armada, item)))
        .filter_map(|(armada, item)| Some((item.workspace.as_deref()?, armada, item)))
        .collect();

    found.sort_by_key(|(_, _, item)| item.landed());

    found
        .into_iter()
        .rev()
        .map(|(ws, armada, item)| {
            let member = RowArmada {
                name: armada.name.clone(),
                item: item.key(),
            };

            (ws, member)
        })
        .collect()
}

/// Each armada's item keys, by name, and whether the item is stalled.
#[must_use]
pub fn stalls(armadas: &[Stored]) -> BTreeMap<String, BTreeMap<String, bool>> {
    armadas
        .iter()
        .map(|armada| {
            let items = armada
                .items
                .iter()
                .map(|item| (item.key(), item.status == ArmadaStatus::Stalled))
                .collect();

            (armada.name.clone(), items)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use serde_json::{Value, json};

    use super::*;

    fn armada(name: &str, items: &[Value]) -> Stored {
        serde_json::from_value(json!({ "name": name, "items": items })).expect("armada")
    }

    fn item(id: &str, status: &str) -> Value {
        json!({ "repo": "app", "id": id, "status": status, "workspace": "w" })
    }

    #[rstest]
    #[case::the_unfinished_item(&[("a", "7", "merged"), ("b", "9", "running")], ("b", "app#9"))]
    #[case::the_first_armada_of_two_running(&[("a", "7", "running"), ("b", "9", "running")], ("a", "app#7"))]
    #[case::the_first_armada_of_two_landed(&[("a", "7", "merged"), ("b", "9", "dropped")], ("a", "app#7"))]
    fn a_workspace_belongs_to_one_item(
        #[case] held: &[(&str, &str, &str)],
        #[case] (name, key): (&str, &str),
    ) {
        let stored: Vec<Stored> = held
            .iter()
            .map(|(name, id, status)| armada(name, &[item(id, status)]))
            .collect();

        assert_eq!(
            membership(&stored).get("w"),
            Some(&RowArmada {
                name: name.to_owned(),
                item: key.to_owned()
            })
        );
    }

    #[test]
    fn a_stalled_item_is_marked_for_the_blocks_waiting_on_it() {
        let stored = [armada(
            "night",
            &[item("7", "running"), item("9", "stalled")],
        )];

        assert_eq!(
            stalls(&stored),
            BTreeMap::from([(
                "night".to_owned(),
                BTreeMap::from([("app#7".to_owned(), false), ("app#9".to_owned(), true)])
            )])
        );
    }

    #[test]
    fn a_landed_item_waits_on_nobody() {
        let stored = armada(
            "night",
            &[
                json!({ "repo": "app", "id": "7", "status": "merged", "waiting": true, "held": true }),
            ],
        );
        let served = armadas(Input {
            armadas: vec![stored],
            ..Input::default()
        });

        assert_eq!(
            serde_json::to_value(served).expect("json"),
            json!({ "armadas": [{ "name": "night", "mode": "merge", "paused": false, "items": [
                { "key": "app#7", "repo": "app", "id": "7", "title": "", "status": "merged" }
            ] }] })
        );
    }

    /// The slim types must follow the shape the scheduler writes.
    #[test]
    fn a_file_the_scheduler_writes_reads_back_whole() {
        let written = ob_armada::Armada {
            name: "night".to_owned(),
            mode: ob_armada::Mode::Pr,
            paused: true,
            pauses: 0,
            focus: Some("app#9".to_owned()),
            at_once: Some(2),
            priority: None,
            created_at: None,
            closed_at: None,
            items: vec![ob_armada::Item {
                repo: "app".to_owned(),
                id: "9".to_owned(),
                title: "Wire the panel".to_owned(),
                after: vec!["app#7".to_owned()],
                status: ob_armada::Status::PrOpen,
                held: true,
                waiting: true,
                why: Some("waits on app#7".to_owned()),
                workspace: Some("gh-app-9".to_owned()),
                pr: Some(12),
                ..Default::default()
            }],
        };
        let read: Stored =
            serde_json::from_value(serde_json::to_value(written).expect("json")).expect("reads");

        assert_eq!(
            serde_json::to_value(armadas(Input {
                armadas: vec![read],
                slugs: BTreeMap::from([("app".to_owned(), "acme/app".to_owned())]),
                ..Input::default()
            }))
            .expect("json"),
            json!({ "armadas": [{ "name": "night", "mode": "pr", "paused": true, "focus": "app#9", "atOnce": 2,
                "items": [{ "key": "app#9", "repo": "app", "id": "9", "title": "Wire the panel",
                    "after": ["app#7"], "status": "pr-open", "held": true, "waiting": true,
                    "reason": "waits on app#7", "workspace": "gh-app-9", "pr": 12,
                    "prUrl": "https://github.com/acme/app/pull/12" }] }] })
        );
    }
}
