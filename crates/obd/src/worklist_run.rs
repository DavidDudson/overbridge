//! `POST /refresh/worklist[?force=1]` answered in obd.
//!
//! One run per window however many panes ask: the plan (`ob_refresh::worklist_refresh::plan_boards`), one cached read per
//! board (key `Board::key`, 60 s, stale for 10 min after a failure, 4 at a time), then
//! the reads merged into the list obd holds. A failed read that has an earlier one
//! serves it with a note; with none it adds a note and no rows, and the repo's last good rows stay
//! in that list. A GitHub read is refused while the rate gate is paused unless the refresh is
//! forced, and a failed one feeds the gate. The reply is `{served: <ms>}`; `worklist` is published
//! when the list changes. A config not read here (`Fail::Unsupported`) is left to the upstream: `answer`
//! returns none. The board cache keys are per process, and the reads run on blocking threads of
//! this process.

use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use ob_cache::{Cache, GetOptions, Options};
use ob_env::Env;
use ob_ghcli::{RateBudget, RateGate};
use ob_git::worktree::Cli;
use ob_refresh::worklist_board::{CommandRunner, Ctx, Scope};
use ob_refresh::worklist_refresh::{Board, Read, plan_boards, read_board};
use ob_refresh::worklist_values::Values;
use serde_json::json;

use crate::events::Events;
use crate::handler::Reply;
use crate::worklist_store::WorklistStore;

/// The path of the route.
pub(crate) const ROUTE: &str = "/refresh/worklist";

/// A board read, and the run that merges them, stay fresh this long.
const TTL_MS: i64 = 60_000;

/// A failed read serves the earlier one for this long.
const STALE_MS: i64 = 10 * 60_000;

/// Board reads at once.
const BOARDS_IN_FLIGHT: usize = 4;

/// The failure of a run whose config is left to the upstream.
const UNSUPPORTED: &str = "worklist config not read here";

type Fetching<Value> = Pin<Box<dyn Future<Output = Result<Value, String>> + Send>>;

struct Inner {
    env: Env,
    gate: Arc<RateGate>,
    boards: Cache<(i64, Read)>,
    run: Cache<i64>,
    unsupported: AtomicBool,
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
                    vocabulary: crate::providers::PROVIDERS.vocabulary(),
                },
                gate,
                boards: cache_of(BOARDS_IN_FLIGHT),
                run: cache_of(1),
                unsupported: AtomicBool::new(false),
            }),
        }
    }
}

impl Inner {
    /// One board read on a blocking thread; a failed one is an error, so the cache serves the earlier read.
    async fn read(self: Arc<Self>, board: Board, force: bool) -> Result<(i64, Read), String> {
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
        let started = now_ms();
        let read = crate::meter::blocking("view", "worklist".to_owned(), move || {
            let values = Values::new(&env.meta()).forced(force);
            let ctx = Ctx {
                bots: crate::providers::BOTS,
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
            return Ok((started, read));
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
    async fn board(self: Arc<Self>, board: Board, force: bool) -> (i64, Read) {
        let name = board.name().to_owned();
        let failed = board.failed();
        let scope = board.scope();
        let key = board.key();
        let me = Arc::clone(&self);
        let fetch = move || -> Fetching<(i64, Read)> { Box::pin(me.read(board, force)) };
        let opts = GetOptions::new(TTL_MS, STALE_MS);
        let opts = if force { opts.force() } else { opts };

        match self.boards.get(&key, fetch, opts).await {
            Ok(got) => match got.error {
                Some(why) => last_read(&name, &why, got.value.1, now_ms()),
                None => got.value,
            },
            Err(err) => {
                let line = first_line(&err.0);
                let note = if line.starts_with(&format!("{name}:")) {
                    line.to_owned()
                } else {
                    format!("{name}: {line}")
                };

                let read = Read {
                    rows: Vec::new(),
                    notes: vec![note],
                    failed,
                    scope,
                    ..Read::default()
                };

                (now_ms(), read)
            }
        }
    }

    /// The plan, every board, then the list obd holds; the time its oldest read was started.
    async fn once(
        self: Arc<Self>,
        store: WorklistStore,
        scope: Option<Scope>,
        force: bool,
    ) -> Result<i64, String> {
        let mut at = now_ms();
        let env = self.env.clone();
        let planned =
            tokio::task::spawn_blocking(move || plan_boards(&env, &Cli, crate::providers::WORK))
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
            .map(|board| match scope {
                Some(chosen) => board.scoped(chosen),
                None => board,
            })
            .map(|board| tokio::spawn(Arc::clone(&self).board(board, force)))
            .collect();
        let mut reads = Vec::with_capacity(tasks.len());

        for task in tasks {
            let (read_at, read) = task.await.map_err(|err| err.to_string())?;

            at = at.min(read_at);
            reads.push(read);
        }
        store.merge(&plan.notes, reads, at);
        self.unsupported.store(false, Ordering::SeqCst);

        Ok(at)
    }
}

fn last_read(name: &str, why: &str, mut read: Read, now: i64) -> (i64, Read) {
    read.notes.push(format!(
        "{name}: {} (showing the last read)",
        first_line(why)
    ));

    (now, read)
}

/// Answer one `POST /refresh/worklist[?scope=]`; none when the upstream must (a config not read here).
pub(crate) async fn answer(
    handle: &WorklistHandle,
    store: &WorklistStore,
    events: &Events,
    scope: Option<Scope>,
    force: bool,
) -> Option<Reply> {
    let (inner, held) = (Arc::clone(&handle.inner), store.clone());
    let fetch = move || -> Fetching<i64> { Box::pin(inner.once(held, scope, force)) };
    let key = format!("worklist:{}", scope.map_or("", Scope::name));
    let opts = GetOptions::new(TTL_MS, STALE_MS);
    let opts = if force { opts.force() } else { opts };

    match handle.inner.run.get(&key, fetch, opts).await {
        Ok(got) => {
            // the refresher serves its own cache, so only a new build is a change
            if store.take_change() {
                events.publish("worklist");
                events.publish("work-index");
            }

            Some(Reply::json(200, &json!({ "served": got.value })))
        }
        Err(_) if handle.inner.unsupported.load(Ordering::SeqCst) => None,
        Err(err) => Some(Reply::json(502, &json!({ "error": err.0 }))),
    }
}

#[cfg(test)]
mod tests {
    use ob_ghcli::system_clock;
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

    #[test]
    fn a_stale_read_served_after_a_failure_does_not_age_the_run() {
        let (at, read) = last_read("app", "gh: 502\nmore", Read::default(), 500);

        assert_eq!(
            (at, read.notes),
            (500, vec!["app: gh: 502 (showing the last read)".to_owned()])
        );
    }

    #[tokio::test]
    async fn no_repos_hold_an_empty_list_once_per_window() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(dir.path().join("repos.toml"), "").expect("repos");
        let refresher = handle(dir.path());
        let events = Events::default();
        let store = WorklistStore::default();

        let (status, first) = served(answer(&refresher, &store, &events, None, false).await);
        let (_, again) = served(answer(&refresher, &store, &events, None, false).await);
        let held = store.rows().expect("held");

        assert_eq!(status, 200);
        assert_eq!(first, again);
        assert_eq!(
            (
                held["rows"].clone(),
                held["notes"].clone(),
                held["at"].clone(),
                dir.path().join(".overbridge/worklist.json").exists()
            ),
            (json!([]), json!([]), first["served"].clone(), false)
        );
    }

    #[tokio::test]
    async fn a_run_over_a_cached_board_is_stamped_with_when_that_board_was_read() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(
            dir.path().join("repos.toml"),
            "[repos.app]\nurl = \"git@github.com:acme/app.git\"\ndefault_branch = \"main\"\n",
        )
        .expect("repos");
        std::fs::write(
            dir.path().join("config.yml"),
            "version: 1\ngithub-orgs: [acme]\ndefaults:\n  project-management:\n    name: github\n    project: acme/app\n",
        )
        .expect("config");
        let refresher = handle(dir.path());
        let store = WorklistStore::default();
        let plan = plan_boards(&refresher.inner.env, &Cli, crate::providers::WORK).expect("plan");
        let board = plan.boards.first().expect("a board");
        let seed = || -> Fetching<(i64, Read)> {
            Box::pin(std::future::ready(Ok((100, Read::default()))))
        };
        let _seeded = refresher
            .inner
            .boards
            .get(&board.key(), seed, GetOptions::new(TTL_MS, STALE_MS))
            .await;

        let _reply = answer(&refresher, &store, &Events::default(), None, false).await;

        assert_eq!(store.rows().expect("held")["at"], json!(100));
    }

    #[tokio::test]
    async fn a_repo_list_this_port_cannot_read_is_left_to_typescript() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(dir.path().join("repos.toml"), "[repos]\nweb = 3").expect("repos");

        assert_eq!(
            served(
                answer(
                    &handle(dir.path()),
                    &WorklistStore::default(),
                    &Events::default(),
                    None,
                    false
                )
                .await
            ),
            (0, Value::Null)
        );
    }
}
