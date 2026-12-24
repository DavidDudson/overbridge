//! `POST /refresh/worklist[?force=1]` answered in obd (port of `createWorklistRefresher` in `src/server-worklist.ts` and the route in `src/server.ts`).
//!
//! One run per window however many panes ask: the plan (`ob_cli::plan_boards`), one cached read per board (key `Board::key`, 60 s, stale
//! for 10 min after a failure, 4 at a time), then `<meta>/worklist.json` written from the merged reads. A failed read that has an earlier
//! one serves it with a note; with none it adds a note and no rows, and the repo's last good rows stay in the cache. A GitHub read
//! is refused while the rate gate is paused unless the refresh is forced, and a failed one feeds the gate. The reply is `{served: <ms>}`;
//! `worklist` is published when it moves. A config this port does not read (`Fail::Unsupported`) is left to the TS server: `answer` returns none.
//! Differences from TS: the board cache keys carry a different digest (they are per process), and the reads run on blocking threads of
//! this process, not a worker.

use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use ob_cache::{Cache, GetOptions, Options};
use ob_cli::env::Env;
use ob_cli::git::Cli;
use ob_cli::worklist_board::{CommandRunner, Ctx};
use ob_cli::worklist_refresh::{Board, Read, finish_reads, plan_boards, read_board};
use ob_cli::worklist_values::Values;
use ob_gh::{RateBudget, RateGate};
use serde_json::json;

use crate::events::Events;
use crate::handler::Reply;

/// The path of the route.
pub(crate) const ROUTE: &str = "/refresh/worklist";

/// A board read, and the run that merges them, stay fresh this long.
const TTL_MS: i64 = 60_000;

/// A failed read serves the earlier one for this long.
const STALE_MS: i64 = 10 * 60_000;

/// Board reads at once.
const BOARDS_IN_FLIGHT: usize = 4;

/// The failure of a run whose config is left to TypeScript.
const UNSUPPORTED: &str = "worklist config not read here";

type Fetching<Value> = Pin<Box<dyn Future<Output = Result<Value, String>> + Send>>;

struct Inner {
    env: Env,
    gate: Arc<RateGate>,
    boards: Cache<Read>,
    run: Cache<i64>,
    unsupported: AtomicBool,
    published: AtomicI64,
}

/// The refresher of the work list.
#[derive(Clone)]
pub(crate) struct WorklistHandle {
    inner: Arc<Inner>,
}

impl std::fmt::Debug for WorklistHandle {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("WorklistHandle").finish_non_exhaustive()
    }
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|since| i64::try_from(since.as_millis()).ok())
        .unwrap_or_default()
}

fn first_line(text: &str) -> &str {
    text.lines().next().unwrap_or("")
}

fn cache_of<Value: Clone + Send + 'static>(in_flight: usize) -> Cache<Value> {
    Cache::new(Options {
        max_in_flight: in_flight,
        ..Options::default()
    })
}

impl WorklistHandle {
    /// A refresher that reads the boards of the repos under `root`, behind `gate`.
    #[must_use]
    pub(crate) fn new(root: &std::path::Path, gate: Arc<RateGate>) -> Self {
        Self {
            inner: Arc::new(Inner {
                env: Env {
                    root: root.to_path_buf(),
                    cwd: root.to_path_buf(),
                    name: None,
                },
                gate,
                boards: cache_of(BOARDS_IN_FLIGHT),
                run: cache_of(1),
                unsupported: AtomicBool::new(false),
                published: AtomicI64::new(0),
            }),
        }
    }
}

impl Inner {
    /// One board read on a blocking thread; a failed one is an error, so the cache serves the earlier read.
    async fn read(self: Arc<Self>, board: Board, force: bool) -> Result<Read, String> {
        let paused = self.gate.message().filter(|_| !force);

        if board.is_github()
            && let Some(why) = paused
        {
            return Err(why);
        }
        // a Jira board reads pull requests from GitHub too, so a pause stops that part
        let facts = paused.is_none();
        let env = self.env.clone();
        let github = board.is_github();
        let read = tokio::task::spawn_blocking(move || {
            let values = Values::new(&env.meta());
            let ctx = Ctx {
                runner: &CommandRunner,
                values: &values,
                vars: &|name| std::env::var(name).ok(),
                now: &now_ms,
            };

            read_board(&ctx, &board, facts)
        })
        .await
        .map_err(|err| err.to_string())?;

        for why in &read.partial {
            let _seen = self.gate.observe(why, RateBudget::Core);
        }

        if read.failed.is_empty() {
            self.observe_unread(&read);
            return Ok(read);
        }
        let why = read
            .notes
            .first()
            .cloned()
            .unwrap_or_else(|| "read failed".to_owned());
        if github {
            let _seen = self.gate.observe(&why, RateBudget::Core);
        }

        Err(why)
    }

    /// Feeds the gate the notes of a read whose pull requests failed, so a rate limit there pauses too.
    fn observe_unread(&self, read: &Read) {
        let unread = read
            .notes
            .iter()
            .filter(|note| !read.stale_facts.is_empty() && !read.partial.contains(note));

        for note in unread {
            let _seen = self.gate.observe(note, RateBudget::Core);
        }
    }

    /// One board through its cache entry; a failure with nothing to serve is a note and no rows.
    async fn board(self: Arc<Self>, board: Board, force: bool) -> Read {
        let name = board.name().to_owned();
        let repos = board.repos();
        let key = board.key();
        let me = Arc::clone(&self);
        let fetch = move || -> Fetching<Read> { Box::pin(me.read(board, force)) };
        let opts = GetOptions::new(TTL_MS, STALE_MS);
        let opts = if force { opts.force() } else { opts };

        match self.boards.get(&key, fetch, opts).await {
            Ok(got) => match got.error {
                Some(why) => {
                    let mut stale = got.value;

                    stale.notes.push(format!(
                        "{name}: {} (showing the last read)",
                        first_line(&why)
                    ));

                    stale
                }
                None => got.value,
            },
            Err(err) => {
                let line = first_line(&err.0);
                let note = if line.starts_with(&format!("{name}:")) {
                    line.to_owned()
                } else {
                    format!("{name}: {line}")
                };

                Read {
                    rows: Vec::new(),
                    notes: vec![note],
                    failed: repos,
                    ..Read::default()
                }
            }
        }
    }

    /// The plan, every board, then the cache file; the time it was written.
    async fn once(self: Arc<Self>, force: bool) -> Result<i64, String> {
        let env = self.env.clone();
        let planned = tokio::task::spawn_blocking(move || plan_boards(&env, &Cli))
            .await
            .map_err(|err| err.to_string())?;
        let Ok(plan) = planned else {
            self.unsupported.store(true, Ordering::SeqCst);

            return Err(UNSUPPORTED.to_owned());
        };
        // spawned together, awaited in plan order, so the rows keep it
        let tasks: Vec<_> = plan
            .boards
            .into_iter()
            .map(|board| tokio::spawn(Arc::clone(&self).board(board, force)))
            .collect();
        let mut reads = Vec::with_capacity(tasks.len());

        for task in tasks {
            reads.push(task.await.map_err(|err| err.to_string())?);
        }
        let at = now_ms();
        let env = self.env.clone();
        let notes = plan.notes;
        let wrote = tokio::task::spawn_blocking(move || finish_reads(&env, &notes, reads, at))
            .await
            .map_err(|err| err.to_string())?;

        self.unsupported.store(wrote.is_err(), Ordering::SeqCst);

        wrote
            .map(|_rows| at)
            .map_err(|_unsupported| UNSUPPORTED.to_owned())
    }
}

/// Answer one `POST /refresh/worklist`; none when the TS server must (a config this port does not read).
pub(crate) async fn answer(handle: &WorklistHandle, events: &Events, force: bool) -> Option<Reply> {
    let inner = Arc::clone(&handle.inner);
    let fetch = move || -> Fetching<i64> { Box::pin(inner.once(force)) };
    let opts = GetOptions::new(TTL_MS, STALE_MS);
    let opts = if force { opts.force() } else { opts };

    match handle.inner.run.get("worklist", fetch, opts).await {
        Ok(got) => {
            // the refresher serves its own cache, so only a new build is a change
            if handle.inner.published.swap(got.value, Ordering::SeqCst) != got.value {
                events.publish("worklist");
            }

            Some(Reply::json(200, &json!({ "served": got.value })))
        }
        Err(_) if handle.inner.unsupported.load(Ordering::SeqCst) => None,
        Err(err) => Some(Reply::json(502, &json!({ "error": err.0 }))),
    }
}

#[cfg(test)]
mod tests {
    use ob_gh::system_clock;
    use serde_json::Value;

    use super::*;

    fn handle(root: &std::path::Path) -> WorklistHandle {
        WorklistHandle::new(root, Arc::new(RateGate::new(system_clock())))
    }

    fn served(reply: Option<Reply>) -> (u16, Value) {
        reply.map_or((0, Value::Null), |got| {
            (
                got.status,
                serde_json::from_str(&got.body).unwrap_or_default(),
            )
        })
    }

    #[tokio::test]
    async fn no_repos_write_an_empty_list_once_per_window() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(dir.path().join("repos.toml"), "").expect("repos");
        let refresher = handle(dir.path());
        let events = Events::default();

        let (status, first) = served(answer(&refresher, &events, false).await);
        let (_, again) = served(answer(&refresher, &events, false).await);
        let written: Value = serde_json::from_str(
            &std::fs::read_to_string(dir.path().join(".overbridge/worklist.json")).expect("cache"),
        )
        .expect("json");

        assert_eq!(status, 200);
        assert_eq!(first, again);
        assert_eq!(
            (
                written["rows"].clone(),
                written["notes"].clone(),
                written["at"].clone()
            ),
            (json!([]), json!([]), first["served"].clone())
        );
    }

    #[tokio::test]
    async fn a_repo_list_this_port_cannot_read_is_left_to_typescript() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(dir.path().join("repos.toml"), "[repos]\nweb = 3").expect("repos");

        assert_eq!(
            served(answer(&handle(dir.path()), &Events::default(), false).await),
            (0, Value::Null)
        );
    }
}
