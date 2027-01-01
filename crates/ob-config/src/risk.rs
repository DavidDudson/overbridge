//! The agent-risk settings a user may override for one workspace, and the overlay that applies them.
//!
//! An override sits above every config layer. It is read from the workspace's record in `state.json` on each use,
//! so it takes effect without a restart.

use std::collections::BTreeMap;
use std::path::Path;

use ob_proto::state_view::{self, StateError, Workspaces};
use ob_shellview::Vocabulary;
use serde_json::{Map, Value};

use crate::{
    APPROVAL_KINDS, Approvals, RootLayers, auto_merge_slugs, comment_mode, load_config_file,
    load_root_layers, needs_local_review, pr_open, registry, resolve_config,
};

/// One overridable setting. A new one is a row in [`RISK_SETTINGS`].
#[derive(Debug, Clone, Copy)]
pub struct RiskSetting {
    /// The config key, which is also the name on the command line.
    pub key: &'static str,
    /// Where the resolved config holds it.
    pub pointer: &'static str,
    pub label: &'static str,
    /// Loosest first, so the strictest of several repos is the last one held. `true` and `false` are booleans.
    pub values: &'static [&'static str],
}

pub const AUTOMERGE: &str = "watch.automerge";
pub const AUTO_MERGE: &str = "agent.auto-merge";
pub const LOCAL_REVIEW: &str = "agent.local-review";
pub const PR_OPEN: &str = "agent.pr-open";
pub const SHIP_PR: &str = "review.ship-pr";
pub const LOOP_APPROVE: &str = "loop.approve";
pub const COMMENTS_MODE: &str = "comments.mode";

const MERGES: &[&str] = &["true", "false"];
const ASKS: &[&str] = &["false", "true"];

pub const RISK_SETTINGS: &[RiskSetting] = &[
    RiskSetting {
        key: AUTOMERGE,
        pointer: "/watch/automerge",
        label: "Merge when green",
        values: MERGES,
    },
    RiskSetting {
        key: AUTO_MERGE,
        pointer: "/agent/autoMerge",
        label: "Auto-merge",
        values: MERGES,
    },
    RiskSetting {
        key: LOCAL_REVIEW,
        pointer: "/agent/localReview",
        label: "Local review",
        values: ASKS,
    },
    RiskSetting {
        key: "agent.approvals.comments",
        pointer: "/agent/approvals/comments",
        label: "Approve code comments",
        values: ASKS,
    },
    RiskSetting {
        key: "agent.approvals.agent-files",
        pointer: "/agent/approvals/agentFiles",
        label: "Approve agent files",
        values: ASKS,
    },
    RiskSetting {
        key: "agent.approvals.readmes",
        pointer: "/agent/approvals/readmes",
        label: "Approve READMEs",
        values: ASKS,
    },
    RiskSetting {
        key: "agent.approvals.docs",
        pointer: "/agent/approvals/docs",
        label: "Approve docs",
        values: ASKS,
    },
    RiskSetting {
        key: PR_OPEN,
        pointer: "/agent/prOpen",
        label: "Open PR as",
        values: &["ready", "ready-on-green", "draft"],
    },
    RiskSetting {
        key: SHIP_PR,
        pointer: "/review/shipPr",
        label: "Review panel before push",
        values: ASKS,
    },
    RiskSetting {
        key: LOOP_APPROVE,
        pointer: "/loop/approve",
        label: "Plan approval",
        values: &["auto", "ask"],
    },
    RiskSetting {
        key: COMMENTS_MODE,
        pointer: "/comments/mode",
        label: "Posted comments",
        values: &["all", "proposal", "none"],
    },
];

#[must_use]
pub fn risk_setting(key: &str) -> Option<&'static RiskSetting> {
    RISK_SETTINGS.iter().find(|setting| setting.key == key)
}

impl RiskSetting {
    /// The stored value a typed word names; `None` when the setting does not take it.
    #[must_use]
    pub fn parse(&self, word: &str) -> Option<Value> {
        self.values.contains(&word).then(|| match word {
            "true" => Value::Bool(true),
            "false" => Value::Bool(false),
            other => Value::String(other.to_owned()),
        })
    }
}

/// A stored value as the word that sets it.
#[must_use]
pub fn risk_word(value: &Value) -> String {
    value
        .as_str()
        .map_or_else(|| value.to_string(), str::to_owned)
}

/// One workspace's overrides. Keys and values no setting takes are dropped.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Overrides(BTreeMap<String, Value>);

impl Overrides {
    #[must_use]
    pub fn new<'entries>(
        entries: impl IntoIterator<Item = (&'entries String, &'entries Value)>,
    ) -> Self {
        Self(
            entries
                .into_iter()
                .filter(|(key, value)| {
                    risk_setting(key).is_some_and(|setting| {
                        setting.parse(&risk_word(value)).as_ref() == Some(*value)
                    })
                })
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect(),
        )
    }

    /// The overrides of `ws` under `root`; none for no workspace.
    ///
    /// # Errors
    /// `state.json` cannot be read. A caller takes its strictest answer then.
    pub fn read(root: &Path, ws: Option<&str>) -> Result<Self, StateError> {
        let Some(ws) = ws else {
            return Ok(Self::default());
        };
        let path = root.join(".overbridge").join("state.json");
        let Some(state) = state_view::read(std::fs::read_to_string(path))? else {
            return Ok(Self::default());
        };
        let Some(record) = Workspaces::of(&state)?.record(ws)? else {
            return Ok(Self::default());
        };

        let Some(held) = record.fields().get("overrides") else {
            return Ok(Self::default());
        };

        held.as_object()
            .map(Self::new)
            .ok_or_else(|| StateError::Shape {
                at: format!("workspaces.{ws}.overrides"),
                found: state_view::describe(Some(held)),
                wanted: "a mapping",
            })
    }

    /// The overrides for config read from `folder`: those of `bound`, the caller's own workspace, wherever the folder
    /// is, else of the workspace the folder sits in.
    ///
    /// # Errors
    /// `state.json` cannot be read.
    pub fn for_folder(root: &Path, bound: Option<&str>, folder: &Path) -> Result<Self, StateError> {
        let inside = folder
            .strip_prefix(root)
            .ok()
            .and_then(|under| under.components().next())
            .and_then(|first| first.as_os_str().to_str());

        Self::read(root, bound.or(inside))
    }

    #[must_use]
    pub fn get(&self, key: &str) -> Option<&Value> {
        self.0.get(key)
    }

    #[must_use]
    pub fn flag(&self, key: &str) -> Option<bool> {
        self.get(key).and_then(Value::as_bool)
    }

    #[must_use]
    pub fn word(&self, key: &str) -> Option<&str> {
        self.get(key).and_then(Value::as_str)
    }

    /// Lay the overrides over a resolved config.
    pub fn apply(&self, config: &mut Value) {
        for (key, value) in &self.0 {
            if let Some(setting) = risk_setting(key) {
                set_at(config, setting.pointer, value.clone());
            }
        }
    }
}

fn set_at(config: &mut Value, pointer: &str, value: Value) {
    let mut at = config;

    for part in pointer.split('/').skip(1) {
        if !at.is_object() {
            *at = Value::Object(Map::new());
        }
        let Some(map) = at.as_object_mut() else {
            return;
        };
        at = map.entry(part).or_insert(Value::Null);
    }

    *at = value;
}

/// The repo file of `ws`'s worktree under the root's layers; the layers alone when the file cannot be read.
fn resolved(root: &Path, layers: &RootLayers, ws: &str, repo: Option<&str>) -> Option<Value> {
    let owner = registry(root)
        .into_iter()
        .find(|(name, _slug)| Some(name.as_str()) == repo)
        .and_then(|(_name, slug)| slug.split('/').next().map(str::to_owned));
    let filed = repo.and_then(|name| {
        let file = root.join(ws).join(name).join("overbridge.yml");

        load_config_file(&file, repo, layers, owner.as_deref()).ok()
    });

    filed.or_else(|| resolve_config(None, repo, layers.file(), layers, owner.as_deref()).ok())
}

/// What `ws` holds for `setting` with no override, the strictest of its repos; `None` when the config cannot be read.
#[must_use]
pub fn inherited(
    root: &Path,
    ws: &str,
    repos: &[String],
    setting: &RiskSetting,
    vocabulary: Vocabulary,
) -> Option<String> {
    let layers = load_root_layers(&root.join("config.yml"), vocabulary).ok()?;
    let each: Vec<Option<&str>> = if repos.is_empty() {
        vec![None]
    } else {
        repos.iter().map(|repo| Some(repo.as_str())).collect()
    };
    let rank = |word: &String| setting.values.iter().position(|value| value == word);
    let strictest = |words: Vec<String>| words.into_iter().max_by_key(rank);
    let from_config = |fallback: &str| {
        let words = each.iter().map(|repo| {
            resolved(root, &layers, ws, *repo)
                .and_then(|found| found.pointer(setting.pointer).map(risk_word))
                .unwrap_or_else(|| fallback.to_owned())
        });

        strictest(words.collect())
    };

    match setting.key {
        AUTOMERGE => {
            let off = layers.to_json().pointer(setting.pointer) == Some(&Value::Bool(false));

            Some((!off).to_string())
        }
        AUTO_MERGE => {
            let opted = auto_merge_slugs(root, vocabulary);
            let slugs = registry(root);
            let on = !repos.is_empty()
                && repos.iter().all(|repo| {
                    slugs.iter().any(|(name, slug)| {
                        name == repo && opted.contains(&slug.to_ascii_lowercase())
                    })
                });

            Some(on.to_string())
        }
        LOCAL_REVIEW => Some(needs_local_review(root, None, repos, vocabulary).to_string()),
        PR_OPEN => strictest(
            each.iter()
                .map(|repo| pr_open(root, None, *repo, vocabulary).name().to_owned())
                .collect(),
        ),
        COMMENTS_MODE => Some(
            comment_mode(root, None, repos, vocabulary)
                .name()
                .to_owned(),
        ),
        SHIP_PR => from_config("true"),
        LOOP_APPROVE => from_config("ask"),
        key => {
            let kind = key
                .rsplit('.')
                .next()
                .filter(|kind| APPROVAL_KINDS.contains(kind))?;
            let all = each.iter().filter_map(|repo| {
                resolved(root, &layers, ws, *repo).map(|found| Approvals::from_config(&found))
            });

            Some(Approvals::any(all).needs(kind).to_string())
        }
    }
}

/// One setting as a workspace holds it.
#[derive(Debug, Clone)]
pub struct RiskRow {
    pub setting: &'static RiskSetting,
    /// `unknown` when the config cannot be read.
    pub value: String,
    pub overridden: bool,
}

impl RiskRow {
    /// The value a press moves on to.
    #[must_use]
    pub fn next(&self) -> &'static str {
        let values = self.setting.values;
        // the last value is the strictest, so a press on an unread one never loosens
        if self.value == "unknown" {
            return values.last().copied().unwrap_or_default();
        }
        let after = values
            .iter()
            .position(|value| *value == self.value)
            .map_or(0, |at| at.saturating_add(1));

        values
            .get(after)
            .or_else(|| values.first())
            .copied()
            .unwrap_or_default()
    }
}

/// Every setting of `ws`, with `overrides` above what its `repos` inherit.
pub fn risk_rows<'run>(
    root: &'run Path,
    ws: &'run str,
    repos: &'run [String],
    overrides: &'run Overrides,
    vocabulary: Vocabulary,
) -> impl Iterator<Item = RiskRow> + 'run {
    RISK_SETTINGS.iter().map(move |setting| {
        let held = overrides.get(setting.key);
        let value = held.map_or_else(
            || {
                inherited(root, ws, repos, setting, vocabulary)
                    .unwrap_or_else(|| "unknown".to_owned())
            },
            risk_word,
        );

        RiskRow {
            setting,
            value,
            overridden: held.is_some(),
        }
    })
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use serde_json::json;

    use super::{Overrides, RISK_SETTINGS, RiskRow, StateError, risk_setting};
    use crate::{Approvals, CommentMode, PrOpen, comment_mode, needs_local_review, pr_open};

    fn overrides(value: &serde_json::Value) -> Overrides {
        value
            .as_object()
            .map_or_else(Overrides::default, Overrides::new)
    }

    #[test]
    fn an_override_replaces_the_value_and_leaves_the_rest() {
        let mut config = json!({"agent": {"prOpen": "ready", "localReview": false}});

        overrides(&json!({"agent.pr-open": "draft", "agent.approvals.docs": true}))
            .apply(&mut config);

        assert_eq!(
            config,
            json!({"agent": {"prOpen": "draft", "localReview": false, "approvals": {"docs": true}}})
        );
    }

    #[test]
    fn a_key_or_value_no_setting_takes_is_dropped() {
        let held = overrides(
            &json!({"guard.deny": [], "agent.local-review": "yes", "loop.approve": "auto"}),
        );

        assert_eq!(held, overrides(&json!({"loop.approve": "auto"})));
    }

    #[test]
    fn an_unreadable_state_is_an_error_not_no_override() {
        let root = tempfile::tempdir().expect("a temporary folder");
        std::fs::create_dir_all(root.path().join(".overbridge")).expect("meta");
        std::fs::write(root.path().join(".overbridge/state.json"), "{").expect("state");

        let read = Overrides::read(root.path(), Some("w1"));

        assert!(matches!(read, Err(StateError::Syntax(_))), "{read:?}");
    }

    #[test]
    fn overrides_that_are_not_a_mapping_are_an_error() {
        let root = tempfile::tempdir().expect("a temporary folder");
        std::fs::create_dir_all(root.path().join(".overbridge")).expect("meta");
        let state = r#"{"version":1,"workspaces":{"w1":{"repos":{},"overrides":["x"]}}}"#;
        std::fs::write(root.path().join(".overbridge/state.json"), state).expect("state");

        let read = Overrides::read(root.path(), Some("w1"));

        assert!(matches!(read, Err(StateError::Shape { .. })), "{read:?}");
    }

    #[test]
    fn an_override_wins_over_the_config_in_each_reader_and_only_for_its_workspace() {
        let dir = tempfile::tempdir().expect("a temporary folder");
        let root = dir.path();
        let meta = root.join(".overbridge");
        std::fs::create_dir_all(meta.join("agent")).expect("meta");
        std::fs::write(root.join("config.yml"), "version: 1\n").expect("config");
        let state = json!({"workspaces": {
            "w1": {"repos": {}, "overrides": {
                "agent.local-review": false,
                "agent.pr-open": "ready",
                "comments.mode": "none",
                "agent.approvals.docs": true,
                "agent.approvals.comments": false,
            }},
            "w2": {"repos": {}},
        }});
        std::fs::write(meta.join("state.json"), state.to_string()).expect("state");
        for ws in ["w1", "w2"] {
            std::fs::write(Approvals::marker(&meta, ws), "comments\n").expect("marker");
        }
        let words = ob_provider_all::PROVIDERS.vocabulary();
        let read = |ws: &str| {
            (
                needs_local_review(root, Some(ws), ["app"], words),
                pr_open(root, Some(ws), Some("app"), words),
                comment_mode(root, Some(ws), ["app"], words) == CommentMode::None,
                Approvals::read_marker(&meta, ws).map(Approvals::kinds),
            )
        };

        assert_eq!(read("w1"), (false, PrOpen::Ready, true, Some(vec!["docs"])));
        assert_eq!(
            read("w2"),
            (true, PrOpen::Draft, false, Some(vec!["comments"]))
        );
    }

    #[test]
    fn a_press_moves_to_the_following_value_and_wraps() {
        let setting = risk_setting("agent.pr-open").expect("a setting");
        let next = |value: &str| {
            RiskRow {
                setting,
                value: value.to_owned(),
                overridden: false,
            }
            .next()
        };

        assert_eq!(
            ["ready", "draft", "unknown"].map(next),
            ["ready-on-green", "ready", "draft"]
        );
    }

    #[test]
    fn every_setting_parses_its_own_values() {
        for setting in RISK_SETTINGS {
            for value in setting.values {
                assert!(setting.parse(value).is_some(), "{} {value}", setting.key);
            }
            assert_eq!(
                risk_setting(setting.key).map(|found| found.key),
                Some(setting.key)
            );
        }
    }
}
