//! What `overbridge start` reads of a `project-management` provider: item title, branch and workspace names, the
//! item an existing branch names and `agent-rules` facts.

use std::path::Path;

use serde_json::Value;

use super::pm::{ItemProviders, ProcPath, Provider, Settings};

/// What `agent-rules` match an item on.
pub use super::pm::ItemFacts;

/// Why an item's names cannot be had: the words printed after `overbridge: `.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NameFault(String);

impl std::fmt::Display for NameFault {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.write_str(&self.0)
    }
}

impl From<String> for NameFault {
    fn from(message: String) -> Self {
        Self(message)
    }
}

impl From<NameFault> for String {
    fn from(fault: NameFault) -> Self {
        fault.0
    }
}

/// A `project-management` block, bound to the repo folder and the `PATH` its `gh` and `jira` run with.
#[derive(Debug, Clone)]
pub struct ItemNames<'run> {
    settings: Settings,
    dir: &'run Path,
    path: Option<&'run str>,
    tracker: String,
    items: ItemProviders,
}

/// Minutes since the epoch in base 36, left-padded to six characters: the suffix of a stamped branch name.
#[must_use]
pub fn branch_stamp(now_ms: u64) -> String {
    super::brief::branch_stamp(now_ms)
}

impl<'run> ItemNames<'run> {
    /// The provider `block` names.
    ///
    /// # Errors
    /// The block names no known tracker or project, or its settings do not fit the tracker.
    pub fn new(
        block: &Value,
        dir: &'run Path,
        path: Option<&'run str>,
        items: ItemProviders,
    ) -> Result<Self, NameFault> {
        let settings = Settings::from_json(block).ok_or_else(|| {
            NameFault("project-management names no known tracker or project".to_owned())
        })?;
        let proc = ProcPath { dir, path };

        Provider::new(settings.clone(), &proc, items).map_err(|refusal| NameFault(refusal.0))?;

        Ok(Self {
            items,
            settings,
            dir,
            path,
            tracker: block
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
        })
    }

    /// The tracker's name, as `not found in <tracker>` says it.
    #[must_use]
    pub fn tracker(&self) -> &str {
        &self.tracker
    }

    fn with<Out>(
        &self,
        read: impl FnOnce(&Provider<'_>) -> Result<Out, NameFault>,
    ) -> Result<Out, NameFault> {
        let proc = ProcPath {
            dir: self.dir,
            path: self.path,
        };
        let provider = Provider::new(self.settings.clone(), &proc, self.items)
            .map_err(|refusal| NameFault(refusal.0))?;

        read(&provider)
    }

    /// An item's title, none when unreadable.
    ///
    /// # Errors
    /// The tracker cannot be reached at all.
    pub fn title(&self, id: &str) -> Result<Option<String>, NameFault> {
        self.with(|provider| provider.title(id).map_err(|refusal| NameFault(refusal.0)))
    }

    /// The branch name for an item, ending in `-<stamp>` when one is given.
    ///
    /// # Errors
    /// The tracker refuses to say the item's type, which a `{type}` template needs.
    pub fn branch_name(
        &self,
        id: &str,
        title: &str,
        stamp: Option<&str>,
    ) -> Result<String, NameFault> {
        self.with(|provider| {
            provider
                .branch_name_stamped(id, title, stamp)
                .map_err(|refusal| NameFault(refusal.0))
        })
    }

    /// Whether workspace names are made from the ticket title.
    ///
    /// # Errors
    /// The provider cannot be set up.
    pub fn titled_workspaces(&self, next_major: bool) -> Result<bool, NameFault> {
        self.with(|provider| Ok(provider.titled_workspaces(next_major)))
    }

    /// The name of the workspace of an item of `repo`; `title` saves a second read of it.
    ///
    /// # Errors
    /// The provider cannot be set up.
    pub fn workspace_name(
        &self,
        id: &str,
        repo: &str,
        title: Option<&str>,
        next_major: bool,
    ) -> Result<String, NameFault> {
        self.with(|provider| Ok(provider.workspace_name(id, repo, title, next_major)))
    }

    /// The id of the item a branch names, empty when it names none.
    ///
    /// # Errors
    /// The provider cannot be set up.
    pub fn id_from_branch(&self, branch: &str) -> Result<String, NameFault> {
        self.with(|provider| Ok(provider.id_from_branch(branch)))
    }

    /// The facts `agent-rules` match on, none when the item cannot be read.
    ///
    /// # Errors
    /// The tracker cannot be reached at all.
    pub fn facts(&self, id: &str) -> Result<Option<ItemFacts>, NameFault> {
        self.with(|provider| provider.facts(id).map_err(|refusal| NameFault(refusal.0)))
    }
}
