//! `agent.approvals`: which kinds of change need the user's approval, and the marker a workspace's scaffold writes for them.

use std::path::{Path, PathBuf};

use serde_json::Value;

/// The config names of the kinds, in the order the marker and the brief list them.
pub const APPROVAL_KINDS: &[&str] = &["agent-files", "readmes", "docs", "comments"];

const STORED: [&str; 4] = ["agentFiles", "readmes", "docs", "comments"];

/// One switch per kind of change; on means the change is proposed for the user to approve.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Approvals([bool; 4]);

impl Default for Approvals {
    fn default() -> Self {
        Self([false, false, false, true])
    }
}

impl Approvals {
    /// The settings of a resolved config; a kind it does not set keeps its default.
    #[must_use]
    pub fn from_config(config: &Value) -> Self {
        let mut out = Self::default();

        for (on, key) in out.0.iter_mut().zip(STORED) {
            if let Some(set) = config
                .pointer("/agent/approvals")
                .and_then(|block| block.get(key))
                .and_then(Value::as_bool)
            {
                *on = set;
            }
        }

        out
    }

    /// A workspace holding several repos needs approval for a kind when any of them does.
    #[must_use]
    pub fn any(all: impl IntoIterator<Item = Self>) -> Self {
        all.into_iter()
            .reduce(|mut held, next| {
                for (on, more) in held.0.iter_mut().zip(next.0) {
                    *on |= more;
                }

                held
            })
            .unwrap_or_default()
    }

    #[must_use]
    pub fn needs(self, kind: &str) -> bool {
        APPROVAL_KINDS
            .iter()
            .zip(self.0)
            .any(|(name, on)| on && *name == kind)
    }

    /// The kinds that need approval.
    #[must_use]
    pub fn kinds(self) -> Vec<&'static str> {
        APPROVAL_KINDS
            .iter()
            .zip(self.0)
            .filter_map(|(name, on)| on.then_some(*name))
            .collect()
    }

    /// Every kind with its setting, as `ship prepare` prints it.
    #[must_use]
    pub fn to_json(self) -> Value {
        Value::Object(
            APPROVAL_KINDS
                .iter()
                .zip(self.0)
                .map(|(name, on)| ((*name).to_owned(), Value::Bool(on)))
                .collect(),
        )
    }

    /// Where a workspace's scaffold leaves the settings for the hook, the proposal gate and the diff pane.
    #[must_use]
    pub fn marker(meta: &Path, ws: &str) -> PathBuf {
        meta.join("agent").join(format!("{ws}.approvals"))
    }

    /// The marker's text: one kind that needs approval per line.
    #[must_use]
    pub fn marker_text(self) -> String {
        self.kinds().iter().flat_map(|kind| [kind, "\n"]).collect()
    }

    /// The settings a workspace launched with; `None` when no scaffold has written them.
    #[must_use]
    pub fn read_marker(meta: &Path, ws: &str) -> Option<Self> {
        let text = std::fs::read_to_string(Self::marker(meta, ws)).ok()?;
        let mut out = Self([false; 4]);

        for (on, name) in out.0.iter_mut().zip(APPROVAL_KINDS) {
            *on = text.lines().any(|line| line == *name);
        }

        Some(out)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::Approvals;

    #[test]
    fn a_config_sets_each_kind_and_the_rest_keep_their_defaults() {
        let table = [
            (json!({}), vec!["comments"]),
            (json!({"agent": {"approvals": {"comments": false}}}), vec![]),
            (
                json!({"agent": {"approvals": {"agentFiles": true, "docs": true}}}),
                vec!["agent-files", "docs", "comments"],
            ),
            (
                json!({"agent": {"approvals": {"readmes": true, "comments": false}}}),
                vec!["readmes"],
            ),
        ];

        for (config, want) in table {
            assert_eq!(Approvals::from_config(&config).kinds(), want, "{config}");
        }
    }

    #[test]
    fn several_repos_need_what_any_of_them_needs() {
        let docs = json!({"agent": {"approvals": {"docs": true, "comments": false}}});
        let readmes = json!({"agent": {"approvals": {"readmes": true, "comments": false}}});
        let both = Approvals::any([&docs, &readmes].map(Approvals::from_config));

        assert_eq!(both.kinds(), ["readmes", "docs"]);
        assert_eq!(Approvals::any([]).kinds(), ["comments"]);
    }

    #[test]
    fn the_marker_round_trips_and_an_empty_one_needs_nothing() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("agent")).unwrap();

        assert_eq!(Approvals::read_marker(dir.path(), "w"), None);

        let off = Approvals::from_config(&json!({"agent": {"approvals": {"comments": false}}}));
        std::fs::write(Approvals::marker(dir.path(), "w"), off.marker_text()).unwrap();

        assert_eq!(Approvals::read_marker(dir.path(), "w"), Some(off));
    }
}
