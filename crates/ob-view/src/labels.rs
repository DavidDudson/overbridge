//! The `labels` view: every workspace a title is known for, removed ones from their outcome records.

use std::collections::{BTreeMap, BTreeSet};

use ob_fs::outcome::Outcome;
use ob_proto::gui::Labels;
use ob_state::{HeadLink, HeadPr, Headline, sidebar_label};
use serde::Deserialize;
use serde_json::Value;

#[derive(Debug, Clone, Default, Deserialize)]
pub struct Input {
    /// Each outcome record's workspace and the title it ended with.
    #[serde(default)]
    pub ended: Vec<(String, Option<String>)>,
    /// Every workspace that exists, which hides what a removal of its name recorded.
    #[serde(default)]
    pub present: BTreeSet<String>,
    /// The top cache of each workspace that has one.
    #[serde(default)]
    pub live: BTreeMap<String, Headline>,
}

/// What every screen calls `ws`, given its top cache.
#[must_use]
pub fn label_of(ws: &str, cache: Option<&Value>) -> String {
    let head = cache.and_then(|cache| Headline::deserialize(cache).ok());

    sidebar_label(ws, &head.unwrap_or_default())
}

/// The title a removed workspace ended with, else that of a PR it still claimed.
#[must_use]
pub fn ended_title(ws: &str, record: &Outcome) -> Option<String> {
    let end = record.end.as_ref()?;
    let claimed_pr = || {
        let links = end.restart.as_ref()?.claims.iter().filter_map(|claim| {
            let key = format!("{}@{}", claim.repo, claim.branch.as_deref()?);
            let title = record.layers.get(&key)?.pr.as_ref()?.title.clone();

            Some(HeadLink {
                pr: Some(HeadPr {
                    title,
                    claimed: None,
                }),
            })
        });
        let head = Headline {
            links: links.collect(),
            ..Headline::default()
        };

        Some(sidebar_label(ws, &head)).filter(|label| label != ws)
    };

    end.title.clone().or_else(claimed_pr)
}

/// A live title wins over the one a removal of the same name recorded.
#[must_use]
pub fn labels(input: Input) -> Labels {
    let live = input.live.into_iter().filter_map(|(ws, head)| {
        let label = sidebar_label(&ws, &head);

        (label != ws).then_some((ws, label))
    });

    Labels {
        labels: input
            .ended
            .into_iter()
            .filter(|(ws, _)| !input.present.contains(ws))
            .filter_map(|(ws, title)| Some((ws, title?)))
            .chain(live)
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use serde_json::json;

    use super::*;

    #[rstest]
    #[case::recorded(json!({"title": "Kept"}), Some("Kept"))]
    #[case::claimed_pr(json!({"restart": {"claims": [{"repo": "app", "branch": "top"}]}}), Some("Mine"))]
    #[case::no_claim(json!({}), None)]
    fn a_removed_workspace_falls_back_to_its_claimed_pr(
        #[case] end: Value,
        #[case] want: Option<&str>,
    ) {
        let record: Outcome = serde_json::from_value(json!({
            "end": end,
            "layers": {
                "app@base": {"pr": {"number": 1, "title": "Below"}},
                "app@top": {"pr": {"number": 2, "title": "feat: Mine"}},
            },
        }))
        .expect("record");

        assert_eq!(ended_title("w1", &record).as_deref(), want);
    }
}
