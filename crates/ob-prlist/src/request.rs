//! Asking a bot for a review: the port its provider fills, and the `gh` it asks through.

use std::path::{Path, PathBuf};

use jiff::Timestamp;
use serde::Serialize;
use serde_json::Value;

/// What one `gh` call said: its exit code and both streams, trimmed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GhReply {
    /// The exit code.
    pub code: i32,
    /// Standard output.
    pub stdout: String,
    /// Standard error.
    pub stderr: String,
}

impl GhReply {
    /// The first line that says why the call failed, else its exit code.
    #[must_use]
    pub fn why_failed(&self) -> String {
        [&self.stderr, &self.stdout]
            .into_iter()
            .find_map(|text| text.lines().next())
            .map_or_else(|| format!("exit {}", self.code), str::to_owned)
    }
}

/// `gh`, behind a trait so tests replay recorded replies.
pub trait Gh {
    /// Runs `gh` with `args`.
    fn run(&self, args: &[String]) -> GhReply;

    /// [`Gh::run`] with borrowed words.
    fn call(&self, args: &[&str]) -> GhReply {
        self.run(&args.iter().map(|arg| (*arg).to_owned()).collect::<Vec<_>>())
    }
}

/// The string at `pointer`, empty when there is none.
#[must_use]
pub fn text<'a>(node: &'a Value, pointer: &str) -> &'a str {
    node.pointer(pointer).and_then(Value::as_str).unwrap_or("")
}

/// The array at `key`, empty when there is none.
#[must_use]
pub fn list<'a>(node: &'a Value, key: &str) -> &'a [Value] {
    node.get(key)
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

/// Whether a bot was asked, and why or why not.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Verdict {
    /// The bot was asked now.
    pub requested: bool,
    /// The reason, as the report prints it.
    pub why: String,
}

impl Verdict {
    /// The bot was asked.
    #[must_use]
    pub fn asked(why: impl Into<String>) -> Self {
        Self {
            requested: true,
            why: why.into(),
        }
    }

    /// The bot was left alone.
    #[must_use]
    pub fn skipped(why: impl Into<String>) -> Self {
        Self {
            requested: false,
            why: why.into(),
        }
    }
}

/// What a checkout's own files say about a bot.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct BotRepo {
    /// The checkout configures the bot.
    pub configured: bool,
    /// Its config reviews drafts without being asked.
    pub drafts: bool,
}

/// The PR a bot is asked to review.
#[derive(Clone, Copy)]
pub struct Ask<'a> {
    /// Runs in the PR's checkout.
    pub gh: &'a dyn Gh,
    /// The repo's `owner/name`.
    pub slug: &'a str,
    /// The PR number.
    pub pr: u64,
    /// `gh pr view --json isDraft,headRefOid,comments,reviews,reviewRequests`.
    pub view: &'a Value,
    /// The repo's resolved config, when it loads.
    pub config: Option<&'a Value>,
    /// Why no comment may be posted here.
    pub comment_refusal: Option<&'static str>,
    /// When the request is judged.
    pub now: Timestamp,
}

impl std::fmt::Debug for Ask<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Ask")
            .field("slug", &self.slug)
            .field("pr", &self.pr)
            .finish_non_exhaustive()
    }
}

/// Why a bot's settings in the checkout could not be read.
#[derive(Debug, thiserror::Error)]
pub enum RepoError {
    #[error("{source}")]
    Settings {
        path: PathBuf,
        source: Box<dyn std::error::Error + Send + Sync>,
    },
}

impl RepoError {
    pub fn settings(
        path: impl Into<PathBuf>,
        source: impl std::error::Error + Send + Sync + 'static,
    ) -> Self {
        Self::Settings {
            path: path.into(),
            source: Box::new(source),
        }
    }
}

/// How one bot is asked for a review.
#[derive(Debug, Clone, Copy)]
pub struct Requester {
    /// Reads the checkout, before `gh` runs.
    pub repo: fn(&Path) -> Result<BotRepo, RepoError>,
    /// Asks, unless the PR shows there is no need.
    pub request: fn(&Ask<'_>, BotRepo) -> Verdict,
}
