//! The tracker ports: how one tracker reads and writes items, and keeps a claimed one in step. A provider crate
//! implements them and a binary injects them.

use ob_env::Env;
use ob_tickets::Style;
use serde_json::Value;

use super::{Edit, ItemFacts, NewItem, Provider, Refusal, Settings, WorkItem};

/// The linked trackers' item ports.
pub type ItemProviders = &'static [ItemProvider];

/// One tracker's item reads and writes.
#[derive(Debug, Clone, Copy)]
pub struct ItemProvider {
    /// The `project-management.name` it serves.
    pub name: &'static str,
    /// How it writes ids and names workspaces.
    pub style: Style,
    /// Why the block's settings do not fit the tracker.
    pub check: fn(&Settings) -> Result<(), Refusal>,
    pub link: fn(&Provider<'_>, &str) -> Result<String, Refusal>,
    pub title: fn(&Provider<'_>, &str) -> Result<Option<String>, Refusal>,
    pub item_types: fn(&Provider<'_>, &str) -> Result<Vec<String>, Refusal>,
    pub assigned: fn(&Provider<'_>) -> Result<Vec<WorkItem>, Refusal>,
    /// The branch template when the block sets none.
    pub default_branch: fn() -> String,
    /// The item id a branch, or else its PR's title, names, given the block's `project`.
    pub named_in: fn(&str, Option<&str>, Option<&str>) -> Option<String>,
    /// The forge issue number an item id is, when the tracker's items are the forge's issues.
    pub forge_number: fn(&str) -> Option<u64>,
    pub lineage: fn(&Provider<'_>, &str) -> Result<Vec<Value>, Refusal>,
    pub facts: fn(&Provider<'_>, &str) -> Result<Option<ItemFacts>, Refusal>,
    pub create: fn(&Provider<'_>, &NewItem) -> Result<WorkItem, Refusal>,
    pub edit: fn(&Provider<'_>, &str, &Edit) -> Result<(), Refusal>,
    /// Give an item just filed the block's `sync` values; what was left unset, and why.
    pub fill_new: fn(&Provider<'_>, &str) -> Vec<String>,
    pub write_estimate: fn(&Provider<'_>, &str, &str) -> Result<String, Refusal>,
    /// The server path that drops the cached reads of these written items, none when nothing is cached.
    pub stale: fn(&Provider<'_>, &[&str]) -> Option<String>,
    pub is_done: fn(&Provider<'_>, &str) -> Result<bool, Refusal>,
    pub parent_of: fn(&Provider<'_>, &str) -> Result<Option<String>, Refusal>,
    pub close: fn(&Provider<'_>, &str) -> Result<(), Refusal>,
    pub add_comment: fn(&Provider<'_>, &str, &str) -> Result<(), Refusal>,
    pub reopen: fn(&Provider<'_>, &str, Option<&str>) -> Result<(), Refusal>,
    pub comment_item: fn(&Provider<'_>, &str, &str) -> Result<bool, Refusal>,
    pub find_by_body: fn(&Provider<'_>, &str) -> Result<Option<WorkItem>, Refusal>,
}

/// The linked trackers' sync ports.
pub type SyncProviders = &'static [SyncProvider];

/// One claim's item, as the tracker sync hands it to a provider.
#[derive(Debug, Clone, Copy)]
pub struct SyncTarget<'a> {
    pub env: &'a Env,
    pub ws: &'a str,
    pub repo: &'a str,
    pub id: &'a str,
    /// The issue's `owner/name` or the ticket's server, once read.
    pub slug: Option<&'a str>,
    /// The resolved `sync.status` block.
    pub board: Option<&'a Value>,
    pub now_ms: u64,
}

/// How a status write went.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusWrite {
    /// What went wrong beside the write, for the log.
    pub warning: Option<String>,
    /// Whether the item moved, or why the write failed.
    pub moved: Result<bool, String>,
}

/// Writes the `sync` block's values to an item, answering what was left unset and why.
pub type FillTicket = fn(&SyncTarget<'_>, &Value) -> Result<Vec<String>, String>;

/// One tracker's sync writes; an error says why, for the log.
#[derive(Debug, Clone, Copy)]
pub struct SyncProvider {
    /// The `project-management.name` it serves.
    pub name: &'static str,
    /// Its items are tickets on a server of their own, not the forge's issues; the ledger records which.
    pub tickets: bool,
    /// Where the item lives: the repo's `owner/name`, or the ticket server.
    pub slug: fn(&SyncTarget<'_>) -> Result<String, String>,
    /// Assign the user; whether this call added them.
    pub assign: fn(&SyncTarget<'_>) -> Result<bool, String>,
    pub unassign: fn(&SyncTarget<'_>) -> Result<(), String>,
    /// Whether the item is still open.
    pub open: fn(&SyncTarget<'_>) -> Result<bool, String>,
    /// Set the status to the named option, leaving an item at one of the later ones; none when the board names nothing
    /// to write to.
    pub status: fn(&SyncTarget<'_>, &str, &[&str]) -> Option<StatusWrite>,
    /// Give the item the fields and labels of the `sync` block, answering what was left unset and why; none for a
    /// tracker that has none.
    pub fill: Option<FillTicket>,
}

impl Provider<'_> {
    /// The web URL of an item.
    ///
    /// # Errors
    /// The repo could not be read, or the tracker has no server URL.
    pub fn link(&self, id: &str) -> Result<String, Refusal> {
        (self.port.link)(self, id)
    }

    /// An item's title, none when the tracker has no such item.
    ///
    /// # Errors
    /// The tracker could not be read.
    pub fn title(&self, id: &str) -> Result<Option<String>, Refusal> {
        (self.port.title)(self, id)
    }

    pub(crate) fn item_types(&self, id: &str) -> Result<Vec<String>, Refusal> {
        (self.port.item_types)(self, id)
    }

    /// The open items assigned to the user.
    pub(crate) fn assigned(&self) -> Result<Vec<WorkItem>, Refusal> {
        (self.port.assigned)(self)
    }

    pub(crate) fn forge_number(&self, id: &str) -> Option<u64> {
        (self.port.forge_number)(id)
    }

    /// The item and the items above it, top first, as `{id,title,status,url}`.
    pub(crate) fn lineage(&self, id: &str) -> Result<Vec<Value>, Refusal> {
        (self.port.lineage)(self, id)
    }

    pub(crate) fn facts(&self, id: &str) -> Result<Option<ItemFacts>, Refusal> {
        (self.port.facts)(self, id)
    }

    pub(crate) fn create_item(&self, item: &NewItem) -> Result<WorkItem, Refusal> {
        (self.port.create)(self, item)
    }

    /// Change an item's title, body, labels and assignees.
    pub(crate) fn edit_item(&self, id: &str, edit: &Edit) -> Result<(), Refusal> {
        (self.port.edit)(self, id, edit)
    }

    pub(crate) fn fill_new(&self, id: &str) -> Vec<String> {
        (self.port.fill_new)(self, id)
    }

    pub(crate) fn write_estimate(&self, id: &str, value: &str) -> Result<String, Refusal> {
        (self.port.write_estimate)(self, id, value)
    }

    pub(crate) fn stale(&self, ids: &[&str]) -> Option<String> {
        (self.port.stale)(self, ids)
    }

    pub(crate) fn is_done(&self, id: &str) -> Result<bool, Refusal> {
        (self.port.is_done)(self, id)
    }

    pub(crate) fn parent_of(&self, id: &str) -> Result<Option<String>, Refusal> {
        (self.port.parent_of)(self, id)
    }

    pub(crate) fn close_item(&self, id: &str) -> Result<(), Refusal> {
        (self.port.close)(self, id)
    }

    pub(crate) fn add_comment(&self, id: &str, text: &str) -> Result<(), Refusal> {
        (self.port.add_comment)(self, id, text)
    }

    pub(crate) fn reopen_item(&self, id: &str, status: Option<&str>) -> Result<(), Refusal> {
        (self.port.reopen)(self, id, status)
    }

    pub(crate) fn comment_item(&self, id: &str, text: &str) -> Result<bool, Refusal> {
        (self.port.comment_item)(self, id, text)
    }

    pub(crate) fn find_by_body(&self, phrase: &str) -> Result<Option<WorkItem>, Refusal> {
        (self.port.find_by_body)(self, phrase)
    }
}
