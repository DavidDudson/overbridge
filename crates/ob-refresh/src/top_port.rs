//! The top item port: a claimed branch's item, read by its tracker's provider crate.

use std::path::Path;
use std::time::Duration;

use ob_tickets::Tickets;
use serde_json::Value;

use crate::prlist_refresh::Gh;
use crate::shared_read::{self, Shared};

const LIMIT: Duration = Duration::from_secs(60);

/// What a provider keeps of a usable `project-management` block.
#[derive(Debug)]
pub struct ItemSettings {
    /// The project the title and hierarchy stores key on.
    pub project: String,
    pub tickets: Tickets,
}

/// One item of a hierarchy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Node {
    pub id: String,
    pub title: String,
    pub status: String,
    pub url: String,
    pub labels: Vec<String>,
    pub facts: Facts,
}

/// What only the lineage store keeps, for the work index.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Facts {
    pub category: Option<String>,
    pub assignee: Option<String>,
    /// The tracker's issue type name.
    pub kind: Option<String>,
    /// Stored for the work index only, not drawn in the top rows.
    pub hidden: bool,
    /// Read too long ago: the work index leaves out what may have changed.
    pub stale: bool,
}

/// Where a provider reads an item: its programs run through the injected `gh` in the repo's folder.
pub struct ItemRead<'a> {
    pub gh: &'a dyn Gh,
    pub dir: &'a Path,
    pub shared: Shared<'a>,
    /// The user asked for this read, so held items are not served.
    pub fresh: bool,
    /// The repo a provider looked up, kept for its later reads.
    pub repo: Option<String>,
}

impl std::fmt::Debug for ItemRead<'_> {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("ItemRead").finish_non_exhaustive()
    }
}

impl ItemRead<'_> {
    /// What a command printed, none when it failed or printed nothing.
    #[must_use]
    pub fn out(&self, cmd: &[&str]) -> Option<String> {
        let words: Vec<String> = cmd.iter().map(|word| (*word).to_owned()).collect();
        let done = self.gh.run_in(&words, self.dir, LIMIT)?;
        let text = done.stdout.trim().to_owned();

        (done.ok && !text.is_empty()).then_some(text)
    }

    /// The item obd holds for the forge's `repo`.
    #[must_use]
    pub fn shared_item(&self, repo: &str, number: &str, fresh: bool) -> shared_read::Item {
        number
            .parse()
            .map_or(shared_read::Item::Unserved, |number| {
                shared_read::item(self.shared, repo, number, fresh)
            })
    }
}

/// One tracker's reads of the top item.
#[derive(Debug, Clone, Copy)]
pub struct TopProvider {
    /// The `project-management.name` it serves.
    pub name: &'static str,
    /// None for a `project-management` block no item can be read with.
    pub settings: fn(&Value) -> Option<ItemSettings>,
    /// The page of an item.
    pub page: fn(&ItemSettings, &mut ItemRead<'_>, &str) -> Option<String>,
    pub title: fn(&ItemSettings, &mut ItemRead<'_>, &str) -> Option<String>,
    /// The item and its parents, top first; empty when it cannot be read. None when a lookup that cannot be served failed.
    pub lineage: fn(&ItemSettings, &mut ItemRead<'_>, &str) -> Option<Vec<Node>>,
}

/// The linked trackers' top item reads.
pub type TopProviders = &'static [TopProvider];
