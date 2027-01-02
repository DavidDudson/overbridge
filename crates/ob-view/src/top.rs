use std::collections::BTreeMap;

use ob_proto::gui::{ButtonSide, StateCard, Top, TopButton, TopLink};
use ob_state::{HeadLink, HeadPr, Headline};
use serde::Deserialize;
use serde_json::Value;

use crate::Ordered;
use crate::sidebar::{named, priority};

/// What a button's `status` command last printed.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ButtonIn {
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub color: Option<String>,
    #[serde(default)]
    pub side: Option<ButtonSide>,
}

/// What `refreshTop` stores (`TopCache`), less what the GUI does not show; fields the model does not name (worktree,
/// reviewers) are ignored.
#[derive(Debug, Clone, Deserialize)]
pub struct Cache {
    pub at: u64,
    #[serde(default)]
    pub headline: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub priority: Option<String>,
    #[serde(default, rename = "priorityIcon")]
    pub priority_icon: Option<String>,
    pub links: Vec<TopLink>,
    #[serde(default)]
    pub buttons: Ordered<ButtonIn>,
    #[serde(default)]
    pub message: Option<String>,
    /// The progress bar reads only whether there are any.
    #[serde(default)]
    pub merged: BTreeMap<String, Value>,
}

/// The inputs of `GET /view/top/<ws>`.
#[derive(Debug, Clone, Deserialize)]
pub struct Input {
    pub ws: String,
    pub cache: Cache,
    #[serde(default)]
    pub state: Option<StateCard>,
}

/// Links, then buttons in the order the cache lists them.
#[must_use]
pub fn top(input: Input) -> Top {
    let Input { ws, cache, state } = input;

    let (title, item) = named(
        &ws,
        &Headline {
            headline: cache.headline.clone(),
            title: cache.title,
            links: cache
                .links
                .iter()
                .map(|link| HeadLink {
                    pr: link.pr.as_ref().map(|pr| HeadPr {
                        title: Some(pr.title.clone()),
                        claimed: pr.claimed,
                    }),
                })
                .collect(),
        },
    );

    Top {
        item,
        priority: priority(cache.priority.as_deref(), cache.priority_icon.as_deref()),
        ws,
        at: cache.at,
        headline: cache.headline,
        title,
        links: cache.links,
        buttons: cache
            .buttons
            .iter()
            .map(|(key, button)| TopButton {
                key: key.to_owned(),
                text: button.text.clone(),
                color: button.color.clone(),
                side: button.side,
            })
            .collect(),
        message: cache.message,
        state,
    }
}
