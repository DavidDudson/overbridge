//! `POST /gh/read` and `POST /gh/invalidate` answered in obd.
//!
//! The routes are over `ob_gh::handle_read` and `ob_gh::handle_invalidate`. The item store shares
//! the client and rate gate of the PR list refresh, so the routes exist only once
//! [`crate::prlist_run::install`] has built them; until then the upstream answers. With
//! `gh-bulk.enabled: false` every read is live (a throwaway store, `fresh` set). A write's
//! invalidation also goes to the upstream, which still holds the PR context store that obd has not
//! taken over.

use ob_proto::state_view::Workspaces;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use ob_config::{ROOT_CONFIG_FILE, load_root_layers};
use ob_forge::ForgeItem;
use ob_gh::{
    GhBulk, GhBulkPolicy, GhRequest, GraphQl, ListRead, ListValue, Need, ReadOptions,
    handle_invalidate_with, parse_invalidation, parse_request, request_problem, run_gh_request,
};
use percent_encoding::percent_decode_str;
use serde_json::{Value, json};

use crate::files::meta_dir;
use crate::handler::Reply;
use crate::watch_stacks::repo_slugs;

/// The path of the read route.
pub(crate) const READ: &str = "/gh/read";

/// The path of the invalidation route.
pub(crate) const INVALIDATE: &str = "/gh/invalidate";

/// The largest read request: 200 numbers or 50 branches or a 1,000 character query, with headroom.
pub(crate) const BODY_MAX: usize = 1 << 20;

/// Misses of one repo that start within this window share a query.
pub const BULK_WINDOW: Duration = Duration::from_millis(100);

/// How long the upstream may take to drop its context entries.
const FORWARD_LIMIT: Duration = Duration::from_millis(800);

const COUNT_LIMIT: Duration = Duration::from_secs(5);

type Answering = Pin<Box<dyn Future<Output = Reply> + Send>>;
type Replying = Pin<Box<dyn Future<Output = String> + Send>>;
type Itemed = Pin<Box<dyn Future<Output = Result<ForgeItem, String>> + Send>>;
type Counting = Pin<Box<dyn Future<Output = Option<u64>> + Send>>;

/// What `gh-bulk` of the root config says: whether the store is on, and how long it holds things.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Settings {
    /// `false`: every read goes to GitHub.
    pub enabled: bool,
    /// The holding times.
    pub policy: GhBulkPolicy,
}

fn seconds(block: &Value, key: &str, fallback: u64) -> u64 {
    block
        .get(key)
        .and_then(Value::as_u64)
        .map_or(fallback, |count| count.saturating_mul(1000))
}

impl Settings {
    /// The `ghBulk` block as the root config prints it; a missing key keeps its default.
    pub(crate) fn from_json(block: &Value) -> Self {
        let base = GhBulkPolicy::default();
        Self {
            enabled: block.get("enabled") != Some(&Value::Bool(false)),
            policy: GhBulkPolicy {
                meta_ttl_ms: seconds(block, "metaTtlSeconds", base.meta_ttl_ms),
                meta_stale_ms: seconds(block, "metaStaleSeconds", base.meta_stale_ms),
                state_ttl_ms: seconds(block, "stateTtlSeconds", base.state_ttl_ms),
                state_settled_ttl_ms: seconds(
                    block,
                    "stateSettledTtlSeconds",
                    base.state_settled_ttl_ms,
                ),
                search_ttl_ms: seconds(block, "searchTtlSeconds", base.search_ttl_ms),
                missing_ttl_ms: seconds(block, "missingTtlSeconds", base.missing_ttl_ms),
                immutable_ttl_ms: seconds(block, "immutableTtlSeconds", base.immutable_ttl_ms),
                low_remaining: block
                    .get("lowRemaining")
                    .and_then(Value::as_u64)
                    .unwrap_or(base.low_remaining),
                max_entries: block
                    .get("maxEntries")
                    .and_then(Value::as_u64)
                    .and_then(|count| usize::try_from(count).ok())
                    .unwrap_or(base.max_entries),
            },
        }
    }

    /// Read from the root config under `root`; the defaults when it cannot be read.
    #[must_use]
    pub fn load(root: &Path) -> Self {
        load_root_layers(
            &root.join(ROOT_CONFIG_FILE),
            crate::providers::PROVIDERS.vocabulary(),
        )
        .ok()
        .and_then(|layers| layers.to_json().get("ghBulk").map(Self::from_json))
        .unwrap_or_else(|| Self::from_json(&Value::Null))
    }
}

/// The routes with the transport erased, so `Core` holds one type.
#[derive(Clone)]
pub struct GhHandle {
    read: Arc<dyn Fn(String) -> Answering + Send + Sync>,
    invalidate: Arc<dyn Fn(Option<String>) -> Answering + Send + Sync>,
    comments: Arc<dyn Fn(String, u64) -> Counting + Send + Sync>,
    item: Arc<dyn Fn(String, u64, bool) -> Itemed + Send + Sync>,
    raw: Arc<dyn Fn(String, bool) -> Replying + Send + Sync>,
    document: Arc<dyn Fn(String, bool, Readable) -> Replying + Send + Sync>,
}

/// Whether the caller can use a reply, asked before it replaces the held one.
pub(crate) type Readable = Arc<dyn Fn(&Value) -> bool + Send + Sync>;

/// What else a write drops, by repo and numbers: the PR context bundles. How many it touched.
pub type Also = Arc<dyn Fn(&str, &[u64]) -> usize + Send + Sync>;

/// Where an invalidation reaches besides the item store.
#[derive(Clone)]
pub struct Links {
    /// The root, for the repos of a workspace.
    pub root: PathBuf,
    /// The upstream's socket, told about each invalidation.
    pub upstream: Option<PathBuf>,
    /// The PR context store.
    pub also: Also,
}

impl std::fmt::Debug for Links {
    fn fmt(&self, file: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        file.debug_struct("Links")
            .field("root", &self.root)
            .field("upstream", &self.upstream)
            .finish_non_exhaustive()
    }
}

impl std::fmt::Debug for GhHandle {
    fn fmt(&self, file: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        file.debug_struct("GhHandle").finish_non_exhaustive()
    }
}

fn live(request: GhRequest) -> GhRequest {
    match request {
        GhRequest::Items {
            repo,
            numbers,
            need,
            body,
            links,
            heads,
            ..
        } => GhRequest::Items {
            repo,
            numbers,
            need,
            fresh: true,
            body,
            links,
            heads,
        },
        GhRequest::Heads {
            repo,
            heads,
            state,
            limit,
            ..
        } => GhRequest::Heads {
            repo,
            heads,
            state,
            limit,
            fresh: true,
        },
        GhRequest::Light {
            repo,
            numbers,
            branches,
            ..
        } => GhRequest::Light {
            repo,
            numbers,
            branches,
            fresh: true,
        },
        GhRequest::Api { args, .. } => GhRequest::Api { args, fresh: true },
        GhRequest::Search { query, limit, .. } => GhRequest::Search {
            query,
            limit,
            fresh: true,
        },
    }
}

/// The repos a workspace holds, as `owner/name`: what a write by its agent may have changed.
#[must_use]
pub(crate) fn repos_of_workspace(root: &Path, name: &str) -> Vec<String> {
    let Some(state) = crate::state_read::reported(&meta_dir(root)) else {
        return Vec::new();
    };
    let Ok(Some(record)) = Workspaces::of(&state)
        .and_then(|all| all.record(name))
        .inspect_err(|error| crate::state_read::report(error))
    else {
        return Vec::new();
    };
    let Ok(slugs) = repo_slugs(root) else {
        return Vec::new();
    };
    let mut out: Vec<String> = Vec::new();
    for repo in crate::state_read::repo_names(record) {
        if let Some(Some(slug)) = slugs.get(repo)
            && !out.contains(slug)
        {
            out.push(slug.clone());
        }
    }
    out
}

pub(crate) fn query_value(query: Option<&str>, key: &str) -> Option<String> {
    let prefix = format!("{key}=");
    query?
        .split('&')
        .find_map(|pair| pair.strip_prefix(prefix.as_str()))
        .map(decode)
}

/// Percent-decoding of a query value; `+` is a space.
fn decode(text: &str) -> String {
    percent_decode_str(&text.replace('+', " "))
        .decode_utf8_lossy()
        .into_owned()
}

impl GhHandle {
    /// The routes over `transport` and `gate`-fed store `bulk`; `fresh_bulk` makes the throwaway store a disabled config reads through.
    /// `upstream` is the socket told about each invalidation.
    #[must_use]
    pub fn new<Transport: GraphQl>(
        bulk: GhBulk<Transport>,
        fresh_bulk: impl Fn() -> GhBulk<Transport> + Send + Sync + 'static,
        settings: Settings,
        links: Links,
    ) -> Self {
        let read_bulk = bulk.clone();
        let store_of = Arc::new(move || {
            if settings.enabled {
                read_bulk.clone()
            } else {
                fresh_bulk()
            }
        });
        let count_store = Arc::clone(&store_of);
        let comments: Arc<dyn Fn(String, u64) -> Counting + Send + Sync> =
            Arc::new(move |repo, number| {
                Box::pin(count_comments(
                    count_store(),
                    repo,
                    number,
                    !settings.enabled,
                ))
            });
        let item_store = Arc::clone(&store_of);
        let item: Arc<dyn Fn(String, u64, bool) -> Itemed + Send + Sync> =
            Arc::new(move |repo, number, force| {
                Box::pin(read_item(
                    item_store(),
                    repo,
                    number,
                    force || !settings.enabled,
                ))
            });
        let document_store = Arc::clone(&store_of);
        let document: Arc<dyn Fn(String, bool, Readable) -> Replying + Send + Sync> =
            Arc::new(move |query, force, readable| {
                Box::pin(document_reply(
                    document_store(),
                    query,
                    force || !settings.enabled,
                    readable,
                ))
            });
        let raw_store = Arc::clone(&store_of);
        let raw: Arc<dyn Fn(String, bool) -> Replying + Send + Sync> =
            Arc::new(move |query, force| {
                Box::pin(raw_reply(raw_store(), query, force || !settings.enabled))
            });
        let read: Arc<dyn Fn(String) -> Answering + Send + Sync> = Arc::new(move |body| {
            let store = store_of();
            Box::pin(async move { read_body(&store, &body, !settings.enabled).await })
        });
        let invalidate: Arc<dyn Fn(Option<String>) -> Answering + Send + Sync> =
            Arc::new(move |query| Box::pin(invalidate_call(bulk.clone(), links.clone(), query)));
        Self {
            read,
            invalidate,
            comments,
            item,
            raw,
            document,
        }
    }

    /// The whole reply to a query of the daemon's own, cached and single-flight; empty when it could not be read.
    pub(crate) async fn raw(&self, query: String, force: bool) -> String {
        (self.raw)(query, force).await
    }

    /// As `raw`, for a document: a reply it cannot read is not held, and an unforced read that
    /// fails answers with the held one.
    pub(crate) async fn document(&self, query: String, force: bool, readable: Readable) -> String {
        (self.document)(query, force, readable).await
    }

    /// One issue or PR with its body, links and comments, from the item store.
    pub(crate) async fn item(
        &self,
        repo: String,
        number: u64,
        force: bool,
    ) -> Result<ForgeItem, String> {
        (self.item)(repo, number, force).await
    }

    pub(crate) async fn review_comments(&self, repo: String, number: u64) -> Option<u64> {
        (self.comments)(repo, number).await
    }
}

async fn raw_reply<Transport: GraphQl>(
    bulk: GhBulk<Transport>,
    query: String,
    live_read: bool,
) -> String {
    match held_reply(bulk, &query, live_read, |_| true).await {
        Some((reply, None)) => reply.to_string(),
        _ => String::new(),
    }
}

async fn document_reply<Transport: GraphQl>(
    bulk: GhBulk<Transport>,
    query: String,
    live_read: bool,
    readable: Readable,
) -> String {
    match held_reply(bulk, &query, live_read, move |reply| readable(reply)).await {
        Some((reply, error)) if error.is_none() || !live_read => reply.to_string(),
        _ => String::new(),
    }
}

/// The cached reply to a query, with why a reload of it failed.
async fn held_reply<Transport: GraphQl>(
    bulk: GhBulk<Transport>,
    query: &str,
    live_read: bool,
    readable: impl Fn(&Value) -> bool + Send + Sync,
) -> Option<(Value, Option<String>)> {
    let key = format!("raw::{query}");
    let check = |reply: &Value| {
        let data = reply.get("data").filter(|data| data.is_object());
        data.filter(|_| readable(reply))
            .map(drop)
            .ok_or_else(|| "the reply holds no data".to_owned())
    };
    match bulk.raw(&key, (query, &json!({})), live_read, check).await {
        Ok(ListRead {
            value: ListValue::Raw(reply),
            error,
            ..
        }) => Some((reply, error)),
        _ => None,
    }
}

async fn count_comments<Transport: GraphQl>(
    bulk: GhBulk<Transport>,
    repo: String,
    number: u64,
    live_read: bool,
) -> Option<u64> {
    let options = ReadOptions {
        fresh: live_read,
        links: true,
        ..ReadOptions::new(Need::State)
    };
    let mut reply = tokio::time::timeout(COUNT_LIMIT, bulk.read(&repo, &[number], &options))
        .await
        .ok()?;
    reply.items.remove(&number)?.item?.review_comments
}

async fn read_item<Transport: GraphQl>(
    bulk: GhBulk<Transport>,
    repo: String,
    number: u64,
    live_read: bool,
) -> Result<ForgeItem, String> {
    let options = ReadOptions {
        fresh: live_read,
        body: true,
        links: true,
        comments: true,
        ..ReadOptions::new(Need::Meta)
    };
    let mut reply = bulk.read(&repo, &[number], &options).await;
    // a failed live read keeps the held item, which would pass for the fresh one asked for
    if let Some(error) = reply.error.clone().filter(|_| live_read) {
        return Err(error);
    }

    reply
        .items
        .remove(&number)
        .and_then(|read| read.item)
        .ok_or_else(|| {
            reply
                .error
                .unwrap_or_else(|| format!("there is no {repo}#{number}"))
        })
}

/// One invalidation: the store's entries, then the upstream's (best effort).
async fn invalidate_call<Transport: GraphQl>(
    bulk: GhBulk<Transport>,
    links: Links,
    query: Option<String>,
) -> Reply {
    let Links {
        root,
        upstream,
        also,
    } = links;
    let raw = query.as_deref();
    let scope = match parse_invalidation(
        query_value(raw, "repo").as_deref(),
        query_value(raw, "ws").as_deref(),
        query_value(raw, "numbers").as_deref(),
    ) {
        Ok(scope) => scope,
        Err(problem) => return Reply::json(400, &json!({ "error": problem.to_string() })),
    };
    let answer = handle_invalidate_with(
        &bulk,
        &scope,
        |name| repos_of_workspace(&root, name),
        |repo, numbers| also(repo, numbers),
    );
    if let Some(sock) = upstream {
        let target = query.map_or_else(
            || INVALIDATE.to_owned(),
            |text| format!("{INVALIDATE}?{text}"),
        );
        // best effort: the upstream's own entries only go a little staler when this fails
        let _sent = crate::upstream::post(&sock, &target, FORWARD_LIMIT)
            .await
            .is_ok();
    }
    Reply::json(200, &answer)
}

/// One read: a bad body or request is a 400; `live` reads past the store (the config turned it off).
async fn read_body<Transport: GraphQl>(
    bulk: &GhBulk<Transport>,
    body: &str,
    live_read: bool,
) -> Reply {
    let request = match parse_request(body) {
        Ok(request) => request,
        Err(problem) => return Reply::json(400, &json!({ "error": problem.to_string() })),
    };
    if let Some(problem) = request_problem(&request) {
        return Reply::json(400, &json!({ "error": problem }));
    }
    let request = if live_read { live(request) } else { request };
    match run_gh_request(bulk, &request).await {
        Ok(reply) => Reply::json(200, &serde_json::to_value(reply).unwrap_or(Value::Null)),
        Err(err) => Reply::json(500, &json!({ "error": err.to_string() })),
    }
}

/// Answer one `POST /gh/read`.
pub(crate) async fn answer_read(handle: &GhHandle, body: &[u8]) -> Reply {
    (handle.read)(String::from_utf8_lossy(body).into_owned()).await
}

/// Answer one `POST /gh/invalidate`; `query` is the raw query string.
pub(crate) async fn answer_invalidate(handle: &GhHandle, query: Option<&str>) -> Reply {
    (handle.invalidate)(query.map(str::to_owned)).await
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use ob_gh::{GhError, RateGate};
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    struct Scripted(Arc<AtomicUsize>, Option<Value>);

    impl GraphQl for Scripted {
        fn query(
            &self,
            _: &str,
            _: &Value,
            _: bool,
        ) -> impl Future<Output = Result<Value, GhError>> + Send {
            self.0.fetch_add(1, Ordering::SeqCst);
            std::future::ready(
                self.1
                    .clone()
                    .ok_or_else(|| GhError::Transport("down".into())),
            )
        }
    }

    #[rstest]
    #[case::plus_is_a_space("a+b%2Bc", "a b+c")]
    #[case::bad_escapes_stay("%zz%4%", "%zz%4%")]
    #[case::percent_before_an_escape("%%41", "%A")]
    #[case::not_utf8_is_replaced("%ff", "\u{fffd}")]
    fn a_query_value_is_decoded_leniently(#[case] input: &str, #[case] want: &str) {
        assert_eq!(decode(input), want);
    }

    #[rstest]
    #[case::read(Some(json!({"data": {"r0": null}})), r#"{"data":{"r0":null}}"#, 1)]
    #[case::failed(None, "", 2)]
    #[tokio::test]
    async fn the_daemons_own_query_is_answered_whole_and_a_good_one_kept(
        #[case] reply: Option<Value>,
        #[case] want: &str,
        #[case] queries: usize,
    ) {
        let count = Arc::new(AtomicUsize::new(0));
        let clock: ob_gh::Clock = Arc::new(|| 0);
        let bulk = GhBulk::new(
            Scripted(Arc::clone(&count), reply),
            Arc::new(RateGate::new(Arc::clone(&clock))),
            clock,
            GhBulkPolicy::default(),
            BULK_WINDOW,
        );

        let first = raw_reply(bulk.clone(), "query{}".into(), false).await;
        let second = raw_reply(bulk, "query{}".into(), false).await;

        assert_eq!((first.as_str(), second.as_str()), (want, want));
        assert_eq!(count.load(Ordering::SeqCst), queries);
    }

    #[tokio::test]
    async fn a_reply_the_reader_cannot_use_is_not_held() {
        let count = Arc::new(AtomicUsize::new(0));
        let clock: ob_gh::Clock = Arc::new(|| 0);
        let bulk = GhBulk::new(
            Scripted(Arc::clone(&count), Some(json!({"data": {"r0": null}}))),
            Arc::new(RateGate::new(Arc::clone(&clock))),
            clock,
            GhBulkPolicy::default(),
            BULK_WINDOW,
        );
        let readable: Readable = Arc::new(|reply| !reply["data"]["r0"].is_null());

        let first =
            document_reply(bulk.clone(), "query{}".into(), false, Arc::clone(&readable)).await;
        let second = document_reply(bulk, "query{}".into(), false, readable).await;

        assert_eq!((first.as_str(), second.as_str()), ("", ""));
        assert_eq!(count.load(Ordering::SeqCst), 2);
    }
}
