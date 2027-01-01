//! The port that reads a forge: one stateless table of functions a provider fills.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use ob_prlist::{Bots, Check};
use serde_json::{Map, Value};

use crate::checks::CheckRow;
use crate::ci::CiRuns;
use crate::context::ContextReply;
use crate::error::ForgeError;
use crate::item::{ForgeItem, ItemKind};
use crate::light::LightError;
use crate::review::{Found, Graphql, LineComment};
use crate::wire::{ApiRead, GhReply, GhRequest};

/// The workspace's claimed PR, for `pr-state` with no number.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClaimedPr {
    /// `owner/name`.
    pub repo: String,
    /// PR number.
    pub pr: u64,
    /// The local head commit.
    pub head: Option<String>,
}

/// What a forge command needs from its caller.
pub trait ForgeHost: Sync {
    /// The server's reply to `req`; none when no server answers, and the provider reads itself.
    fn ask(&self, req: &GhRequest) -> Option<GhReply>;
    /// The server's diff of a PR, or why it has none; none when no server answers.
    fn diff(&self, repo: &str, number: u64, fresh: bool) -> Option<Result<String, String>>;
    /// The default repo: this directory's, else the workspace's only one.
    fn repo(&self) -> Option<String>;
    /// This workspace's claimed PR and the local head.
    fn claimed(&self) -> Option<ClaimedPr>;
    /// Standard output.
    fn out(&self, text: &str);
    /// Standard error.
    fn err(&self, text: &str);
}

/// The bare clone of a repo, by `owner/name`.
pub type BareOf = Box<dyn Fn(&str) -> Option<PathBuf> + Send + Sync>;

/// What a PR's context bundle is built from when no server holds it.
pub struct LocalContext<'a> {
    /// The folder of the shared bundle files.
    pub meta: &'a Path,
    /// Where the clones are.
    pub bare_of: BareOf,
    /// Reads the logs of failing checks.
    pub runs: CiRuns,
    /// The review bots.
    pub bots: Bots,
}

impl std::fmt::Debug for LocalContext<'_> {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("LocalContext")
            .field("meta", &self.meta)
            .finish_non_exhaustive()
    }
}

/// Builds a PR's bundle; see [`Forge::context_locally`].
pub type ContextRead = fn(LocalContext<'_>, slug: &str, number: u64, fresh: bool) -> ContextReply;

/// The newest comment mentioning the signed-in user on each of `urls` that has one. `known` is their login when
/// the caller holds it; `keep` is told a login that had to be read.
pub type MentionScan = fn(
    urls: &[String],
    known: &dyn Fn() -> Option<String>,
    keep: &dyn Fn(&str),
) -> Result<BTreeMap<String, String>, String>;

/// A `repository` search string over these parts; an empty or `all` state is left out.
pub type SearchText =
    fn(Option<&str>, Option<ItemKind>, Option<&str>, text: Option<&str>) -> String;

/// Each of these numbers as a light read's repository holds it.
pub type LightItems =
    fn(repository: &Value, repo: &str, numbers: &[u64]) -> Vec<(u64, Option<ForgeItem>)>;

/// A PR view's check rows and staleness notes against `local_head`.
pub type CheckReport = fn(view: &Value, local_head: &str) -> (Vec<CheckRow>, Vec<String>);

/// What one forge does for the engine crates. Each call that reads owns its async runtime.
#[derive(Debug, Clone, Copy)]
pub struct Forge {
    /// The bulk read commands (`overbridge gh`) with these words; the exit code.
    pub command: fn(&[String], &dyn ForgeHost) -> Result<i32, ForgeError>,
    /// One request against a store of this process alone.
    pub read_locally: fn(&GhRequest) -> Result<GhReply, ForgeError>,
    /// The diff of PR `number` of `repo`.
    pub diff_locally: fn(repo: &str, number: u64, fresh: bool) -> Result<String, String>,
    /// The context bundle of PR `number` of `slug`.
    pub context_locally: ContextRead,
    /// The viewer's pending review of PR `number` of `slug`.
    pub pending_find: fn(Graphql<'_>, slug: &str, number: u64) -> Result<Found, ForgeError>,
    /// Adds one thread to a pending review, giving the comment's id; [`ForgeError::Unplaceable`] for a line the
    /// forge cannot place.
    pub pending_add_to:
        fn(Graphql<'_>, review: &str, LineComment<'_>) -> Result<String, ForgeError>,
    /// Submits a pending review as `event`.
    pub pending_submit:
        fn(Graphql<'_>, review: &str, event: &str, body: &str) -> Result<(), ForgeError>,
    /// Deletes pending comments again; how many are left.
    pub pending_withdraw: fn(Graphql<'_>, ids: &[String]) -> usize,
    /// The queries of a light read of these numbers and branches.
    pub light_queries: fn(numbers: &[u64], branches: &[String]) -> Vec<String>,
    /// The repository object of one reply to a light query.
    pub light_repository: fn(reply: &Value) -> Result<Map<String, Value>, LightError>,
    /// Each of these numbers as a light read's repository holds it.
    pub light_items: LightItems,
    /// Whether these `gh api` words are proven to read, and how.
    pub api_read: fn(&[String]) -> Option<ApiRead>,
    /// The endpoint among `gh api` words.
    pub api_endpoint: fn(&[String]) -> Option<&str>,
    /// A PR view's check rows and staleness notes against `local_head`.
    pub check_report: CheckReport,
    /// The names of the failing checks that are not advisory.
    pub failing_checks: fn(Bots, &[Check]) -> Vec<String>,
    /// The words of an item search.
    pub search_text: SearchText,
    /// Whether `url` is an item page the mention scan can read.
    pub is_item_url: fn(url: &str) -> bool,
    /// See [`MentionScan`].
    pub mention_scan: MentionScan,
}
