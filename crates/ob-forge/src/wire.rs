//! What a bulk read asks of the forge (`POST /gh/read`) and gets back.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::error::ForgeError;
use crate::item::ForgeItem;

/// What a read needs: `Meta` is the item's title, state and labels; `State` is a PR's live checks, mergeability and threads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Need {
    /// Title, state, labels.
    Meta,
    /// Live checks, mergeability, threads.
    State,
}

/// Where an answer came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    /// Read just now.
    Live,
    /// Served from the store.
    Cache,
    /// Served past its TTL while a refetch runs, or because reads are held back.
    Stale,
}

/// One item's answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ItemRead {
    /// The item, or `None` (JSON `null`) when the forge has none.
    pub item: Option<ForgeItem>,
    /// 0 for a live read.
    pub age_ms: u64,
    /// Where it came from.
    pub source: Source,
}

/// A call that only reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ApiRead {
    /// Whether its answer may be held and shared.
    pub cacheable: bool,
}

/// What one `gh api` run said.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApiOut {
    /// The exit code.
    pub code: i32,
    /// Standard output, byte for byte.
    pub stdout: String,
    /// Standard error.
    pub stderr: String,
}

/// One read the server is asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GhRequest {
    /// Issues and PRs of one repo by number.
    Items {
        /// `owner/name`.
        repo: String,
        /// The numbers.
        numbers: Vec<u64>,
        /// What the answer must cover.
        need: Need,
        /// Read live.
        fresh: bool,
        /// The answer must hold the body.
        body: bool,
        /// The answer must hold the closing links.
        links: bool,
        /// The caller's local commit per PR.
        heads: BTreeMap<u64, String>,
    },
    /// PRs of each branch.
    Heads {
        /// `owner/name`.
        repo: String,
        /// Branch names.
        heads: Vec<String>,
        /// `open`, `closed`, `merged` or `all`.
        state: String,
        /// Items per branch, at most.
        limit: usize,
        /// Read live.
        fresh: bool,
    },
    /// The light read pollers ask: state, head, mergeability and checks by number, and the PRs of a branch.
    Light {
        /// `owner/name`.
        repo: String,
        /// Issue or PR numbers.
        numbers: Vec<u64>,
        /// Branch names whose PRs are wanted.
        branches: Vec<String>,
        /// Read live.
        fresh: bool,
    },
    /// A `gh api` read.
    Api {
        /// The words after `gh api`, placeholders filled.
        args: Vec<String>,
        /// Read live.
        fresh: bool,
    },
    /// A search.
    Search {
        /// The search text.
        query: String,
        /// Items, at most.
        limit: usize,
        /// Read live.
        fresh: bool,
    },
}

impl GhRequest {
    /// The `POST /gh/read` body: what `parse_request` reads.
    #[must_use]
    pub fn to_body(&self) -> String {
        let need = |num: Need| match num {
            Need::Meta => "meta",
            Need::State => "state",
        };
        match self {
            Self::Items {
                repo,
                numbers,
                need: num,
                fresh,
                body,
                links,
                heads,
            } => {
                let mut val = json!({
                    "op": "items", "repo": repo, "numbers": numbers, "need": need(*num),
                    "fresh": fresh, "body": body, "links": links,
                });
                if let (false, Some(opts)) = (heads.is_empty(), val.as_object_mut()) {
                    opts.insert(
                        "heads".to_owned(),
                        Value::Object(heads.iter().map(|(kind, handle)| (kind.to_string(), json!(handle))).collect()),
                    );
                }
                val
            }
            Self::Heads {
                repo,
                heads,
                state,
                limit,
                fresh,
            } => json!({
                "op": "heads", "repo": repo, "heads": heads, "state": state, "limit": limit, "fresh": fresh,
            }),
            Self::Light {
                repo,
                numbers,
                branches,
                fresh,
            } => json!({
                "op": "light", "repo": repo, "numbers": numbers, "branches": branches, "fresh": fresh,
            }),
            Self::Api { args, fresh } => json!({ "op": "api", "args": args, "fresh": fresh }),
            Self::Search {
                query,
                limit,
                fresh,
            } => json!({ "op": "search", "query": query, "limit": limit, "fresh": fresh }),
        }
        .to_string()
    }
}

/// The answer to a [`GhRequest`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GhReply {
    /// An items read: each number's answer.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub items: Option<BTreeMap<u64, ItemRead>>,
    /// A list read: the items in order.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub list: Option<Vec<ForgeItem>>,
    /// A heads read: the items by branch.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub by_head: Option<Map<String, Value>>,
    /// A search read: matches the forge counted.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total: Option<u64>,
    /// A light read: the `repository` of the replies, by alias.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub light: Option<Value>,
    /// A list read: 0 when live.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub age_ms: Option<u64>,
    /// Why data is missing or old.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// A `gh api` read: what `gh` said.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub api: Option<ApiOut>,
    /// A `gh api` read the store cannot carry: the caller runs it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub direct: bool,
}

/// Read a server's reply body.
///
/// # Errors
/// The body is not a reply.
pub fn parse_reply(body: &str) -> Result<GhReply, ForgeError> {
    serde_json::from_str(body).map_err(ForgeError::Decode)
}
