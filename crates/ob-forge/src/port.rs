//! The port that reads a forge: one stateless table of functions a provider fills.

use std::path::{Path, PathBuf};

use ob_prlist::Bots;

use crate::ci::CiRuns;
use crate::context::ContextReply;
use crate::error::ForgeError;
use crate::wire::{GhReply, GhRequest};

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

/// The reads of one forge, made by this process. Each call owns its async runtime.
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
}
