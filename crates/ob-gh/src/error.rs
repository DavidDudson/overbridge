//! The typed errors of the GitHub access layer.

use crate::client::GhError;

/// The `overbridge gh` usage text.
pub const GH_USAGE: &str = "usage: overbridge gh issues <n|owner/repo#n>... [--repo r] [--fields a,b] [--body] [--json] [--fresh]   issues and PRs together, one query
       overbridge gh pr-state [<n>...] [--repo r] [--json] [--fresh]                 checks, mergeability, review decision, unresolved threads (no number: this workspace's PR)
       overbridge gh linked <n>... [--repo r] [--json]                               PRs that close an issue / issues a PR closes
       overbridge gh prs [--head <branch>... | --search <text>] [--state open|closed|merged|all] [--repo r] [--limit n] [--json] [--fresh]
       overbridge gh search <query> [--repo r] [--type issues|prs] [--limit n] [--json] [--fresh]
Reads come from the server's shared cache and say how old they are; --fresh reads live. Writes and bodies of comments are not here: use gh.";

/// Why a GitHub read, or the request for it, failed. Cheap to clone: the item store hands one failure to every caller that
/// joined the read.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ReadError {
    /// The call itself failed: the gate's pause, a rate limit, HTTP, transport or an unreadable reply.
    #[error(transparent)]
    Transport(#[from] GhError),
    /// The GraphQL call behind a PR list failed.
    #[error("gh api graphql failed: {0}")]
    Graphql(GhError),
    /// One of the GraphQL calls behind a PR list failed.
    #[error("gh api graphql failed: {source} ({part})")]
    GraphqlPart {
        /// Which call: `search` or `details`.
        part: &'static str,
        /// The failure.
        source: GhError,
    },
    /// The message GitHub, the server or a lower layer gave for the failure.
    #[error("{0}")]
    Reported(String),
    /// A reply without what the call needs, and no message from GitHub.
    #[error("{0}")]
    Missing(&'static str),
    /// GitHub knows no such PR.
    #[error("GitHub has no PR {slug}#{pr}")]
    NoPr {
        /// `owner/name`.
        slug: String,
        /// The PR number.
        pr: u64,
    },
    /// The reviews list is read for a login.
    #[error("the reviews list needs your login")]
    NeedsLogin,
    /// A branch name a query cannot carry.
    #[error("branch name '{0}' has characters a query cannot carry")]
    UnsafeBranch(String),
    /// A list read answered with another kind of list.
    #[error("list read returned another kind")]
    WrongList,
    /// The read ended before it answered.
    #[error("{0}")]
    Dropped(&'static str),
    /// The rate gate is paused, so nothing was sent.
    #[error("{0}")]
    Paused(String),
    /// The server's reply is not a `gh` reply.
    #[error("the server's reply is not a gh reply: {0}")]
    BadReply(String),
    /// The request was refused before any read.
    #[error(transparent)]
    Request(#[from] RequestError),
}

/// Why a request body or query was refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RequestError {
    /// The body is not a JSON request.
    #[error("body must be a JSON request")]
    Body,
    /// The repo is not `owner/name`.
    #[error("repo must be owner/name")]
    Repo,
    /// The workspace name has odd characters.
    #[error("ws is not a workspace name")]
    Workspace,
    /// A field outside its limits.
    #[error("{0}")]
    Invalid(String),
}

/// Why a stored file could not be written.
#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    /// The value could not be encoded.
    #[error(transparent)]
    Encode(#[from] serde_json::Error),
    /// The file could not be written.
    #[error(transparent)]
    Write(#[from] std::io::Error),
}

/// Why `overbridge gh` stopped: the text it prints.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CommandError {
    /// No subcommand, or one that does not exist.
    #[error("{usage}", usage = GH_USAGE)]
    Usage,
    /// A flag problem, with the usage text after it.
    #[error("{0}\n{usage}", usage = GH_USAGE)]
    Flag(String),
    /// A token that is no issue or PR number.
    #[error("'{0}' is not an issue or PR number")]
    BadNumber(String),
    /// A number with no repo to read it from.
    #[error("no repo for '{0}': pass --repo owner/name, or run inside a repo")]
    NoRepoFor(String),
    /// A field name outside the known ones.
    #[error("unknown field '{field}'; fields: {known}")]
    UnknownField {
        /// What was asked.
        field: String,
        /// The fields that exist, comma separated.
        known: String,
    },
    /// `--limit` is no positive number.
    #[error("--limit takes a positive number")]
    Limit,
    /// `--repo` is not `owner/name`.
    #[error(
        "--repo must be owner/name, got '{0}'; for example: overbridge gh issues 12 --repo acme/app"
    )]
    Repo(String),
    /// No number given and no single claimed PR.
    #[error(
        "no PR number given and this workspace has no single claimed PR: overbridge gh pr-state <n>..."
    )]
    NoClaim,
    /// No repo to search.
    #[error("no repo: pass --repo owner/name, or run inside a repo")]
    NoRepo,
    /// `--type` is neither `issues` nor `prs`.
    #[error("--type takes issues or prs")]
    Type,
    /// The read failed.
    #[error(transparent)]
    Read(#[from] ReadError),
}
