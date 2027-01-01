//! `GET /pr-checks?repo=&pr=[&head=]` answered in obd.
//!
//! Reads of a repo's PRs within one window share one call, which also reads that repo's claimed PRs
//! (paged by `PRS_PER_QUERY`). Each PR is then served from the repo's cache entry for `PR_TTL_MS`,
//! or `PR_SETTLED_TTL_MS` once nothing in it is moving (`ob_provider_github_run::ttl_for`). The reply is `{view}`,
//! `{view: null}` for a PR GitHub does not return, or `{}` for one the batch cut short (the client
//! reads it itself), with `error` added when a stale reply is served after a failure.
//!
//! `prs=<n>,<n>` in place of `pr=` answers `{prs: {<n>: {view}|{view: null}|{}}, error?}` from the same
//! one call, and `force=1` reads past the held reply and a pause.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use ob_cache::{Cache, GetOptions, Options, Served as How};
use ob_ghcli::{RateGate, system_clock};
use ob_ids::RepoSlug;
use ob_provider_github_run::{
    BatchPr, GREEN_FILE, GraphQl, PRS_PER_QUERY, TIMES_FILE, batch_query, parse_batch,
    record_greens, record_times, ttl_for,
};
use serde_json::{Value, json};

use crate::claims::{CLAIMED_TTL_MS, ClaimedCache, claimed_by_repo};
use crate::files::meta_dir;
use crate::gh_run::query_value;
use crate::handler::Reply;

pub(crate) const ROUTE: &str = "/pr-checks";

/// Refreshes that start inside this window add their PRs before the one call reads the set.
pub(crate) const BATCH_WINDOW_MS: u64 = 250;

/// A reply older than this is not served even stale.
const PR_STALE_MS: i64 = 10 * 60_000;

/// Calls in flight at once across every repo.
const IN_FLIGHT: usize = 2;

pub(crate) type Prs = Arc<BTreeMap<u64, BatchPr>>;

/// The claimed PRs of a repo (`owner/name`).
pub(crate) type Claimed = Arc<dyn Fn(&str) -> Vec<u64> + Send + Sync>;

/// Why GitHub calls are paused, or none.
pub(crate) type Paused = Arc<dyn Fn() -> Option<String> + Send + Sync>;

/// Gets each repo's fresh reply, to note facts such as the first green. It must not fail the read.
pub(crate) type Views = Arc<dyn Fn(&str, &BTreeMap<u64, BatchPr>) + Send + Sync>;

/// What a read serves: the PRs, and the failure a stale reply was served after.
#[derive(Debug, Clone)]
pub(crate) struct Served {
    pub prs: Prs,
    /// The last failure, or the pause, when `prs` is an older reply.
    pub error: Option<String>,
}

/// What a batcher needs besides its client.
pub(crate) struct Wiring {
    pub claimed: Claimed,
    pub paused: Paused,
    pub views: Option<Views>,
    pub window: Duration,
}

impl std::fmt::Debug for Wiring {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("Wiring")
            .field("window", &self.window)
            .finish_non_exhaustive()
    }
}

/// Coalesces PR reads over one GraphQL client.
pub(crate) struct Batcher<Gql> {
    gql: Arc<Gql>,
    cache: Cache<Prs>,
    wanted: Mutex<HashMap<String, BTreeSet<u64>>>,
    /// Keys written to since their last read; a fetch already running may predate the write.
    written: Mutex<HashSet<String>>,
    wiring: Wiring,
}

impl<Gql> std::fmt::Debug for Batcher<Gql> {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("Batcher").finish_non_exhaustive()
    }
}

fn key_of(repo: &str) -> String {
    // GitHub ignores case in a slug, and callers differ in it
    format!("gh:prs:{}", repo.to_ascii_lowercase())
}

impl<Gql: GraphQl> Batcher<Gql> {
    #[must_use]
    pub(crate) fn new(gql: Arc<Gql>, wiring: Wiring) -> Arc<Self> {
        let cache = Cache::new(Options {
            max_in_flight: IN_FLIGHT,
            on_error: Some(Arc::new(|key, message| {
                tracing::warn!("{key}: {message}");
            })),
            ..Options::default()
        });

        Arc::new(Self {
            gql,
            cache,
            wanted: Mutex::new(HashMap::new()),
            written: Mutex::new(HashSet::new()),
            wiring,
        })
    }

    /// The PRs `numbers` of `repo`. A PR GitHub does not return is `BatchPr::Missing`.
    ///
    /// `force` is a refresh the user asked for, which a rate pause lets through; `heads` are the
    /// local HEADs a PR's reply must match to be served for the longer settled TTL.
    ///
    /// # Errors
    /// The call failed (or is paused) and no earlier reply exists; with one, it is served and the
    /// failure is in `error`.
    pub(crate) async fn get(
        self: &Arc<Self>,
        repo: &str,
        numbers: &[u64],
        force: bool,
        heads: &BTreeMap<u64, String>,
    ) -> Result<Served, String> {
        self.wanted
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .entry(repo.to_owned())
            .or_default()
            .extend(numbers.iter().copied());
        let key = key_of(repo);
        let held = self.cache.peek(&key);
        // rate-limit pause: serving the last reply without a call counts no failure or backoff
        if let Some(why) = (!force).then(|| (self.wiring.paused)()).flatten() {
            return held.map_or(Err(why.clone()), |prs| {
                Ok(Served {
                    prs,
                    error: Some(why),
                })
            });
        }
        let opts = GetOptions::new(
            i64::try_from(ttl_for(held.as_deref(), heads)).unwrap_or(i64::MAX),
            PR_STALE_MS,
        );
        let wrote = self
            .written
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&key);
        let opts = if force || wrote { opts.force() } else { opts };
        let read = self.cache.get(&key, self.fetcher(repo, force), opts).await;
        // a failed re-read leaves the pre-write reply held, so the next read tries again
        if wrote && read.as_ref().map_or(true, |got| got.error.is_some()) {
            self.written
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .insert(key.clone());
        }
        let mut got = read.map_err(|err| err.to_string())?;
        // a PR opened since the reply was read is not in it: read again once
        if numbers.iter().any(|number| !got.value.contains_key(number))
            && got.served != How::Stale
            && let Ok(again) = self
                .cache
                .get(&key, self.fetcher(repo, force), opts.force())
                .await
        {
            got = again;
        }

        Ok(Served {
            prs: got.value,
            error: got.error,
        })
    }

    fn fetcher(
        self: &Arc<Self>,
        repo: &str,
        force: bool,
    ) -> impl FnOnce() -> std::pin::Pin<Box<dyn Future<Output = Result<Prs, String>> + Send>>
    + Send
    + 'static {
        let me = Arc::clone(self);
        let repo = repo.to_owned();

        move || Box::pin(async move { me.fetch(&repo, force).await })
    }

    fn forget(&self, repo: &str) {
        let key = key_of(repo);
        self.cache.forget(&key);
        self.written
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(key);
    }

    async fn fetch(&self, repo: &str, force: bool) -> Result<Prs, String> {
        // the window lets refreshes that start together add their PRs before the call reads the set
        tokio::time::sleep(self.wiring.window).await;
        let (owner, name) = repo.split_once('/').unwrap_or((repo, ""));
        let mut all: BTreeSet<u64> = self
            .wanted
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(repo)
            .unwrap_or_default();
        all.extend((self.wiring.claimed)(repo));
        let numbers: Vec<u64> = all.into_iter().collect();
        let variables = json!({ "owner": owner, "name": name });
        let mut out = BTreeMap::new();
        for page in numbers.chunks(PRS_PER_QUERY) {
            let reply = self
                .gql
                .query(&batch_query(page), &variables, force)
                .await
                .map_err(|err| err.to_string())?;
            out.extend(
                parse_batch(crate::providers::BOTS, &reply, page)
                    .map_err(|err| err.to_string())?
                    .prs,
            );
        }
        if let Some(views) = &self.wiring.views {
            views(repo, &out);
        }

        Ok(Arc::new(out))
    }
}

/// What one request asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Ask {
    repo: String,
    wanted: Wanted,
    force: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Wanted {
    One(u64, Option<String>),
    Many(Vec<u64>),
}

/// A batcher with its client erased, so `Core` holds one type.
#[derive(Clone)]
pub(crate) struct BatchHandle {
    get: Arc<dyn Fn(Ask) -> Answering + Send + Sync>,
    forget: Arc<dyn Fn(&str) + Send + Sync>,
}

type Answering = std::pin::Pin<Box<dyn Future<Output = Reply> + Send>>;

impl std::fmt::Debug for BatchHandle {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("BatchHandle").finish_non_exhaustive()
    }
}

/// The body of one PR's answer.
fn body_of(prs: &BTreeMap<u64, BatchPr>, number: u64, error: Option<String>) -> Value {
    let mut out = serde_json::Map::new();
    match prs.get(&number) {
        Some(BatchPr::View(view)) => {
            out.insert("view".into(), view.json.clone());
        }
        Some(BatchPr::Missing) => {
            out.insert("view".into(), Value::Null);
        }
        Some(BatchPr::Cut) | None => {}
    }
    if let Some(text) = error {
        out.insert("error".into(), Value::from(text));
    }

    Value::Object(out)
}

impl BatchHandle {
    pub(crate) fn read(&self, repo: String, number: u64) -> Answering {
        (self.get)(Ask {
            repo,
            wanted: Wanted::One(number, None),
            force: false,
        })
    }

    /// Drop the held reply of `repo`, after a write to it.
    pub(crate) fn forget(&self, repo: &str) {
        (self.forget)(repo);
    }

    #[cfg(test)]
    pub(crate) fn answering(body: Value) -> Self {
        Self {
            get: Arc::new(move |_| {
                let reply = Reply::json(200, &body);
                Box::pin(async move { reply })
            }),
            forget: Arc::new(|_| {}),
        }
    }

    #[must_use]
    pub(crate) fn new<Gql: GraphQl>(batcher: Arc<Batcher<Gql>>) -> Self {
        let held = Arc::clone(&batcher);

        Self {
            get: Arc::new(move |ask| {
                let batcher = Arc::clone(&batcher);
                Box::pin(async move { reply_to(&batcher, ask).await })
            }),
            forget: Arc::new(move |repo| held.forget(repo)),
        }
    }
}

async fn reply_to<Gql: GraphQl>(batcher: &Arc<Batcher<Gql>>, ask: Ask) -> Reply {
    let Ask {
        repo,
        wanted,
        force,
    } = ask;
    let numbers = match &wanted {
        Wanted::One(number, _) => std::slice::from_ref(number),
        Wanted::Many(numbers) => numbers.as_slice(),
    };
    let heads: BTreeMap<u64, String> = match &wanted {
        Wanted::One(number, Some(sha)) => [(*number, sha.clone())].into(),
        Wanted::One(_, None) | Wanted::Many(_) => BTreeMap::new(),
    };
    let got = match batcher.get(&repo, numbers, force, &heads).await {
        Ok(got) => got,
        Err(text) => return Reply::json(502, &json!({ "error": text })),
    };

    match &wanted {
        Wanted::One(number, _) => Reply::json(200, &body_of(&got.prs, *number, got.error)),
        Wanted::Many(numbers) => {
            let prs: serde_json::Map<String, Value> = numbers
                .iter()
                .map(|number| (number.to_string(), body_of(&got.prs, *number, None)))
                .collect();
            let mut body = json!({ "prs": prs });
            if let (Some(text), Some(fields)) = (got.error, body.as_object_mut()) {
                fields.insert("error".into(), Value::from(text));
            }

            Reply::json(200, &body)
        }
    }
}

/// Claims come from `state.json` and the stack catalogs under `root`, pauses from `gate`; each
/// fresh reply is noted for the first-green record.
#[must_use]
pub(crate) fn live<Gql: GraphQl>(gql: Arc<Gql>, gate: Arc<RateGate>, root: &Path) -> BatchHandle {
    let meta = meta_dir(root);
    let clock = system_clock();
    let claims = {
        let root = root.to_path_buf();
        let meta = meta.clone();
        ClaimedCache::new(
            move || claimed_by_repo(&root, &meta),
            Arc::clone(&clock),
            CLAIMED_TTL_MS,
        )
    };
    let greens = meta.join(GREEN_FILE);
    let times = meta.join(TIMES_FILE);
    let wiring = Wiring {
        claimed: Arc::new(move |slug| claims.of(slug)),
        paused: Arc::new(move || gate.message()),
        views: Some(Arc::new(move |repo, prs| {
            let views = prs.iter().filter_map(|(number, held)| match held {
                BatchPr::View(view) => Some((*number, &view.json)),
                BatchPr::Missing | BatchPr::Cut => None,
            });
            let _added = record_greens(&greens, repo, views, clock());
            let merged = prs.iter().filter_map(|(number, held)| match held {
                BatchPr::View(view) => Some((*number, view.merged.as_ref()?)),
                BatchPr::Missing | BatchPr::Cut => None,
            });
            let _added = record_times(&times, repo, merged);
        })),
        window: Duration::from_millis(BATCH_WINDOW_MS),
    };

    BatchHandle::new(Batcher::new(gql, wiring))
}

fn is_sha(text: &str) -> bool {
    text.len() == 40
        && text
            .bytes()
            .all(|byte| byte.is_ascii_digit() || matches!(byte, b'a'..=b'f'))
}

/// None when the repo, a PR number or the head of a query is not valid.
fn parse(query: Option<&str>) -> Option<Ask> {
    let repo = query_value(query, "repo").filter(|text| text.parse::<RepoSlug>().is_ok())?;
    let number = |text: &str| text.parse::<u64>().ok().filter(|found| *found > 0);
    let wanted = if let Some(list) = query_value(query, "prs") {
        Wanted::Many(list.split(',').map(number).collect::<Option<_>>()?)
    } else {
        let head = match query_value(query, "head") {
            Some(sha) if is_sha(&sha) => Some(sha),
            Some(_) => return None,
            None => None,
        };

        Wanted::One(number(&query_value(query, "pr")?)?, head)
    };
    let force = query_value(query, "force").as_deref() == Some("1");

    Some(Ask {
        repo,
        wanted,
        force,
    })
}

pub(crate) async fn answer(handle: &BatchHandle, query: Option<&str>) -> Reply {
    match parse(query) {
        Some(ask) => (handle.get)(ask).await,
        None => Reply::json(
            400,
            &json!({ "error": "pass repo=<owner/name>, pr=<number> and optionally head=<commit sha>" }),
        ),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;

    use ob_provider_github_run::GhError;
    use rstest::rstest;

    use super::*;

    /// Answers each call with the next scripted reply and keeps the queries it was sent.
    struct Scripted {
        replies: Mutex<VecDeque<Result<Value, GhError>>>,
        queries: Mutex<Vec<String>>,
        forced: Mutex<Vec<bool>>,
    }

    impl Scripted {
        fn new(replies: Vec<Result<Value, GhError>>) -> Arc<Self> {
            Arc::new(Self {
                replies: Mutex::new(replies.into()),
                queries: Mutex::new(Vec::new()),
                forced: Mutex::new(Vec::new()),
            })
        }

        fn sent(&self) -> Vec<String> {
            self.queries
                .lock()
                .map_or_else(|_| Vec::new(), |sent| sent.clone())
        }
    }

    impl GraphQl for Scripted {
        fn query(
            &self,
            query: &str,
            _: &Value,
            forced: bool,
        ) -> impl Future<Output = Result<Value, GhError>> + Send {
            if let Ok(mut sent) = self.queries.lock() {
                sent.push(query.to_owned());
            }
            if let Ok(mut flags) = self.forced.lock() {
                flags.push(forced);
            }

            std::future::ready(
                self.replies
                    .lock()
                    .ok()
                    .and_then(|mut replies| replies.pop_front())
                    .unwrap_or_else(|| Err(GhError::Transport("no more replies".into()))),
            )
        }
    }

    fn reply() -> Value {
        serde_json::from_str(include_str!(
            "../../ob-provider-github-run/tests/fixtures/pr-batch-reply.json"
        ))
        .unwrap_or_default()
    }

    fn golden() -> Value {
        serde_json::from_str(include_str!(
            "../../ob-provider-github-run/tests/golden/pr-batch.json"
        ))
        .unwrap_or_default()
    }

    fn batcher(
        gql: &Arc<Scripted>,
        claimed: Vec<u64>,
        paused: Option<&'static str>,
    ) -> BatchHandle {
        BatchHandle::new(Batcher::new(
            Arc::clone(gql),
            Wiring {
                claimed: Arc::new(move |_| claimed.clone()),
                paused: Arc::new(move || paused.map(str::to_owned)),
                views: None,
                window: Duration::ZERO,
            },
        ))
    }

    async fn body(handle: &BatchHandle, query: &str) -> (u16, Value) {
        let got = answer(handle, Some(query)).await;

        (
            got.status,
            serde_json::from_str(&got.body).unwrap_or_default(),
        )
    }

    #[tokio::test]
    async fn one_call_reads_the_claimed_prs_and_serves_the_views_of_the_recorded_reply() {
        let gql = Scripted::new(vec![Ok(reply())]);
        let handle = batcher(&gql, vec![8, 9, 10, 11, 12], None);

        let (status, seven) = body(&handle, "repo=o/r&pr=7").await;
        assert_eq!(
            (status, &seven["view"]),
            (200, &golden()["parsed"]["prs"]["7"])
        );
        let (_, missing) = body(&handle, "repo=o/r&pr=9").await;
        assert_eq!(missing, json!({ "view": null }));
        let (_, cut) = body(&handle, "repo=o/r&pr=10").await;
        assert_eq!(cut, json!({}));
        assert_eq!(gql.sent().len(), 1);
        assert_eq!(
            gql.sent().first().map(String::as_str),
            Some(batch_query(&[7, 8, 9, 10, 11, 12]).as_str())
        );
    }

    #[tokio::test]
    async fn a_failed_call_is_a_502_with_no_reply_to_serve_and_a_pause_serves_nothing_new() {
        let gql = Scripted::new(vec![Err(GhError::Transport("boom".into()))]);
        let (status, got) = body(&batcher(&gql, vec![], None), "repo=o/r&pr=7").await;
        assert_eq!(
            (status, got),
            (502, json!({ "error": "GitHub request failed: boom" }))
        );

        let idle = Scripted::new(vec![]);
        let (status, got) = body(
            &batcher(&idle, vec![], Some("paused until 12:00")),
            "repo=o/r&pr=7",
        )
        .await;
        assert_eq!(
            (status, got),
            (502, json!({ "error": "paused until 12:00" }))
        );
        assert_eq!(idle.sent(), Vec::<String>::new());
    }

    #[tokio::test]
    async fn a_list_of_prs_and_the_claimed_ones_are_one_call() {
        let gql = Scripted::new(vec![Ok(reply())]);
        let handle = batcher(&gql, vec![8, 9, 10, 11, 12], None);

        let (status, got) = body(&handle, "repo=o/r&prs=7,9,10").await;

        assert_eq!(status, 200);
        assert_eq!(
            got,
            json!({ "prs": {
                "7": { "view": golden()["parsed"]["prs"]["7"] },
                "9": { "view": null },
                "10": {},
            } })
        );
        assert_eq!(gql.sent(), vec![batch_query(&[7, 8, 9, 10, 11, 12])]);
    }

    #[rstest]
    #[case::forced("&force=1", None, true)]
    #[case::after_a_write("", Some("o/r"), false)]
    #[case::after_a_write_in_another_case("", Some("O/R"), false)]
    #[tokio::test]
    async fn a_held_reply_is_read_again(
        #[case] suffix: &str,
        #[case] wrote: Option<&str>,
        #[case] forced: bool,
    ) {
        let gql = Scripted::new(vec![Ok(reply()), Ok(reply())]);
        let handle = batcher(&gql, vec![8, 9, 10, 11, 12], None);
        body(&handle, "repo=o/r&prs=7").await;
        if let Some(repo) = wrote {
            handle.forget(repo);
        }

        body(&handle, &format!("repo=o/r&prs=7{suffix}")).await;

        assert_eq!(gql.sent().len(), 2);
        // a forced read reaches the client as one, so a pause there lets it through
        assert_eq!(
            gql.forced
                .lock()
                .ok()
                .and_then(|flags| flags.last().copied()),
            Some(forced)
        );
    }

    #[tokio::test]
    async fn a_write_is_read_again_until_a_read_succeeds() {
        let gql = Scripted::new(vec![Ok(reply()), Err(GhError::Transport("down".into()))]);
        let writes: Arc<std::sync::OnceLock<BatchHandle>> = Arc::default();
        let during = Arc::clone(&writes);
        let calls = std::sync::atomic::AtomicBool::new(false);
        let claimed = move |_: &str| {
            let first = !calls.swap(true, std::sync::atomic::Ordering::SeqCst);
            during
                .get()
                .filter(|_| first)
                .into_iter()
                .for_each(|held| held.forget("o/r"));

            vec![8, 9, 10, 11, 12]
        };
        let handle = BatchHandle::new(Batcher::new(
            Arc::clone(&gql),
            Wiring {
                claimed: Arc::new(claimed),
                paused: Arc::new(|| None),
                views: None,
                window: Duration::ZERO,
            },
        ));
        writes.set(handle.clone()).unwrap();

        body(&handle, "repo=o/r&prs=7").await;
        body(&handle, "repo=o/r&prs=7").await;
        let (_, third) = body(&handle, "repo=o/r&prs=7").await;

        // the third read did not take the reply as a plain hit
        assert!(third["error"].is_string(), "{third}");
    }

    #[tokio::test]
    async fn a_write_during_a_read_is_not_served_the_older_reply() {
        let gql = Scripted::new(vec![Ok(reply()), Ok(reply())]);
        let writes: Arc<std::sync::OnceLock<BatchHandle>> = Arc::default();
        let during = Arc::clone(&writes);
        let calls = std::sync::atomic::AtomicBool::new(false);
        // asked from inside the first fetch, so the write lands while it runs
        let claimed = move |_: &str| {
            let first = !calls.swap(true, std::sync::atomic::Ordering::SeqCst);
            during
                .get()
                .filter(|_| first)
                .into_iter()
                .for_each(|held| held.forget("o/r"));

            vec![8, 9, 10, 11, 12]
        };
        let handle = BatchHandle::new(Batcher::new(
            Arc::clone(&gql),
            Wiring {
                claimed: Arc::new(claimed),
                paused: Arc::new(|| None),
                views: None,
                window: Duration::ZERO,
            },
        ));
        writes.set(handle.clone()).unwrap();

        body(&handle, "repo=o/r&prs=7").await;
        body(&handle, "repo=o/r&prs=7").await;

        assert_eq!(gql.sent().len(), 2);
    }

    #[rstest]
    #[case("repo=o/r&prs=")]
    #[case("repo=o/r&prs=7,0")]
    #[case("pr=7")]
    #[case("repo=o/r")]
    #[case("repo=o/r&pr=0")]
    #[case("repo=o/r&pr=7&head=abc")]
    #[case("repo=o/r&pr=7&head=AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA")]
    #[tokio::test]
    async fn a_bad_query_is_a_400(#[case] query: &str) {
        let handle = batcher(&Scripted::new(vec![]), vec![], None);

        assert_eq!(
            body(&handle, query).await,
            (
                400,
                json!({ "error": "pass repo=<owner/name>, pr=<number> and optionally head=<commit sha>" })
            )
        );
    }
}
