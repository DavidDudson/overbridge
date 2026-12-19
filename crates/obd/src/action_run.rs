//! `POST /v1/action` answered in obd: the one place a frontend's mutation is carried out.
//!
//! A request names a verb of [`ob_tui_action::VERBS`]; the verb turns its arguments into an `ob` command, which runs as a bounded child of the
//! daemon (the way the spawn spec and the top refresh do). A repeated idempotency key returns the first result and runs nothing, also for a
//! second client that asks while the first is still running. A failed action is forgotten, so the same key can be tried again. The route
//! exists only while `actions.enabled` is on; the panes treat a missing route as "run it yourself".
//!
//! Answers: 200 with the [`ob_tui_action::Reply`] once the command has ended (done or failed), 400 for a body or schema this daemon cannot
//! read, 404 for an unknown action, 422 for arguments the verb refuses.

use std::collections::{HashMap, VecDeque};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use ob_tui_action::{
    ActionSection, Args, Plan, Reply as Done, Request, SCHEMA_VERSION, Status, VERBS, Verb, find,
};
use serde_json::json;
use tokio::sync::OnceCell;

use crate::export_run::ob_program;
use crate::handler::Reply;

/// A request is a few arguments.
pub(crate) const BODY_MAX: usize = 65_536;

/// What a command came to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    /// The exit code, when the command ran to the end.
    pub exit: Option<i32>,
    /// What it printed, both streams.
    pub output: String,
    /// Why it did not run to the end: it could not start, or it timed out.
    pub error: Option<String>,
}

/// Runs the command of a plan; the daemon's own is [`ChildRunner`], the tests inject a fake.
pub trait Runner: Send + Sync + 'static {
    /// Run `plan` for at most `limit`.
    fn run(&self, plan: &Plan, limit: Duration) -> impl Future<Output = Outcome> + Send;
}

/// Runs a plan as a child of the daemon: `program` with the plan's arguments, from the workspaces root.
#[derive(Debug, Clone)]
pub struct ChildRunner {
    program: OsString,
    root: PathBuf,
}

impl Runner for ChildRunner {
    async fn run(&self, plan: &Plan, limit: Duration) -> Outcome {
        let mut command = tokio::process::Command::new(&self.program);

        command
            .args(&plan.argv)
            .env("OVERBRIDGE_ROOT", &self.root)
            // an action is the user's, asked from a pane they confirmed it in; a daemon started under an agent must not make it the agent's
            .env_remove("CLAUDECODE")
            .envs(plan.env.iter().map(|(key, value)| (key, value)))
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true);
        let child = match command.spawn() {
            Ok(child) => child,
            Err(why) => {
                return failed(format!(
                    "could not start {}: {why}",
                    self.program.to_string_lossy()
                ));
            }
        };

        match tokio::time::timeout(limit, child.wait_with_output()).await {
            Err(_late) => failed(format!("timed out after {} s", limit.as_secs())),
            Ok(Err(why)) => failed(format!("could not finish: {why}")),
            Ok(Ok(out)) => Outcome {
                exit: out.status.code(),
                output: format!(
                    "{}{}",
                    String::from_utf8_lossy(&out.stdout),
                    String::from_utf8_lossy(&out.stderr)
                ),
                error: None,
            },
        }
    }
}

const fn failed(error: String) -> Outcome {
    Outcome {
        exit: None,
        output: String::new(),
        error: Some(error),
    }
}

/// The last `keep` bytes of `text`, from a character boundary.
fn tail_of(text: &str, keep: usize) -> String {
    let start = text.len().saturating_sub(keep);

    (start..=text.len())
        .find_map(|at| text.get(at..))
        .unwrap_or_default()
        .to_owned()
}

/// Finished actions by key, oldest first, so the window stays bounded.
#[derive(Debug, Default)]
struct Ledger {
    cells: HashMap<String, Arc<OnceCell<Done>>>,
    order: VecDeque<String>,
}

impl Ledger {
    /// The cell of `key`: the one already there, or a new one that pushes the oldest finished one out past `kept`. A cell still running is never pushed out, so a second client asking for its key waits for it.
    fn cell(&mut self, key: &str, kept: usize) -> Arc<OnceCell<Done>> {
        if let Some(found) = self.cells.get(key) {
            return Arc::clone(found);
        }
        let cell = Arc::new(OnceCell::new());

        self.cells.insert(key.to_owned(), Arc::clone(&cell));
        self.order.push_back(key.to_owned());
        while self.order.len() > kept {
            let Some(at) = self.order.iter().position(|queued| {
                self.cells
                    .get(queued)
                    .is_some_and(|held| held.initialized())
            }) else {
                break;
            };

            if let Some(oldest) = self.order.remove(at) {
                self.cells.remove(&oldest);
            }
        }

        cell
    }

    /// Drop `key` if it still holds `cell`, so a failed action can be asked again.
    fn forget(&mut self, key: &str, cell: &Arc<OnceCell<Done>>) {
        if self
            .cells
            .get(key)
            .is_some_and(|held| Arc::ptr_eq(held, cell))
        {
            self.cells.remove(key);
            self.order.retain(|queued| queued != key);
        }
    }
}

struct Inner<Run> {
    section: ActionSection,
    verbs: &'static [Verb],
    runner: Run,
    ledger: Mutex<Ledger>,
}

/// The action route of one daemon.
pub struct ActionHandle<Run> {
    inner: Arc<Inner<Run>>,
}

impl<Run> Clone for ActionHandle<Run> {
    fn clone(&self) -> Self {
        Self {
            inner: Arc::clone(&self.inner),
        }
    }
}

impl<Run> std::fmt::Debug for ActionHandle<Run> {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("ActionHandle").finish_non_exhaustive()
    }
}

/// The handle the daemon holds.
pub type Handle = ActionHandle<ChildRunner>;

impl Handle {
    /// The daemon's handle: every verb of the build, run by the `ob` binary beside the daemon.
    #[must_use]
    pub fn native(section: ActionSection, root: &Path) -> Self {
        Self::new(
            section,
            VERBS,
            ChildRunner {
                program: ob_program(),
                root: root.to_path_buf(),
            },
        )
    }
}

fn refuse(status: u16, why: &str) -> Reply {
    Reply::json(status, &json!({ "error": why }))
}

impl<Run: Runner> ActionHandle<Run> {
    /// A handle over `verbs`, running commands with `runner`.
    #[must_use]
    pub fn new(section: ActionSection, verbs: &'static [Verb], runner: Run) -> Self {
        Self {
            inner: Arc::new(Inner {
                section,
                verbs,
                runner,
                ledger: Mutex::new(Ledger::default()),
            }),
        }
    }

    /// What the body asks for, or the reply that refuses it.
    fn admit(&self, body: &[u8]) -> Result<(Request, Plan), Reply> {
        let request: Request = serde_json::from_slice(body)
            .map_err(|why| refuse(400, &format!("not an action request: {why}")))?;

        if request.schema != SCHEMA_VERSION {
            return Err(refuse(
                400,
                &format!(
                    "action schema {} is not supported; this daemon speaks {SCHEMA_VERSION}",
                    request.schema
                ),
            ));
        }
        let verb = find(self.inner.verbs, &request.action)
            .ok_or_else(|| refuse(404, &format!("unknown action {}", request.action)))?;
        let plan = (verb.plan)(Args::new(&request.args))
            .map_err(|why| refuse(422, &format!("{}: {why}", request.action)))?;

        Ok((request, plan))
    }

    async fn run(&self, request: &Request, plan: &Plan) -> Done {
        let outcome = self
            .inner
            .runner
            .run(plan, self.inner.section.limit())
            .await;
        let status = if outcome.error.is_none() && outcome.exit == Some(0) {
            Status::Done
        } else {
            Status::Failed
        };
        let error = outcome.error.or_else(|| {
            (status == Status::Failed).then(|| {
                format!(
                    "exited with {}",
                    outcome
                        .exit
                        .map_or_else(|| "no code".to_owned(), |code| code.to_string())
                )
            })
        });

        tracing::info!(action = %request.action, client = %request.client_id, ?status, "action ran");

        Done {
            id: request.idempotency_key.clone(),
            status,
            exit: outcome.exit,
            output: tail_of(outcome.output.trim_end(), self.inner.section.tail()),
            error,
        }
    }

    /// The result of the action: the first one under its key, else a run. Callers that ask while it runs wait for that run.
    async fn execute(&self, request: &Request, plan: &Plan) -> Done {
        let key = format!("{}\u{1f}{}", request.action, request.idempotency_key);
        let cell = self
            .inner
            .ledger
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .cell(&key, self.inner.section.remembered());
        let done = cell.get_or_init(|| self.run(request, plan)).await.clone();

        if done.status == Status::Failed {
            self.inner
                .ledger
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .forget(&key, &cell);
        }

        done
    }

    /// Answer one `POST /v1/action`. `publish` is told `action:<name>` once the action has ended, so every frontend refreshes.
    pub async fn answer(&self, body: &[u8], publish: impl Fn(&str) + Send) -> Reply {
        let (request, plan) = match self.admit(body) {
            Ok(admitted) => admitted,
            Err(refusal) => return refusal,
        };
        let done = self.execute(&request, &plan).await;

        publish(&format!("action:{}", request.action));

        serde_json::to_value(&done).map_or_else(
            |why| refuse(500, &why.to_string()),
            |value| Reply::json(200, &value),
        )
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use ob_tui_action::ArgError;
    use pretty_assertions::assert_eq;
    use serde_json::{Value, json};

    use super::*;

    fn echo(args: Args<'_>) -> Result<Plan, ArgError> {
        Ok(Plan {
            argv: vec!["echo".to_owned(), args.name("ws")?.to_owned()],
            env: vec![],
        })
    }

    static VERBS_UNDER_TEST: &[Verb] = &[Verb {
        name: "test.echo",
        plan: echo,
    }];

    /// Counts its runs, and yields so a second caller really does arrive while the first runs; fails `bad` workspaces.
    #[derive(Default)]
    struct Fake {
        runs: AtomicUsize,
    }

    impl Runner for Fake {
        async fn run(&self, plan: &Plan, _limit: Duration) -> Outcome {
            self.runs.fetch_add(1, Ordering::SeqCst);
            for _turn in 0..3 {
                tokio::task::yield_now().await;
            }
            let bad = plan.argv.iter().any(|word| word == "bad");

            Outcome {
                exit: Some(i32::from(bad)),
                output: plan.argv.join(" "),
                error: None,
            }
        }
    }

    fn handle() -> ActionHandle<Fake> {
        ActionHandle::new(ActionSection::default(), VERBS_UNDER_TEST, Fake::default())
    }

    fn body(action: &str, ws: &str, key: &str, client: &str) -> Vec<u8> {
        json!({ "schema": 1, "action": action, "args": { "ws": ws }, "idempotencyKey": key, "clientId": client })
            .to_string()
            .into_bytes()
    }

    fn json_of(reply: &Reply) -> Value {
        serde_json::from_str(&reply.body).unwrap_or_default()
    }

    #[tokio::test]
    async fn two_clients_with_one_key_cause_one_run_and_get_one_result() {
        let item = handle();
        let (tui_body, gui_body) = (
            body("test.echo", "w1", "k1", "tui"),
            body("test.echo", "w1", "k1", "gui"),
        );
        let (tui, gui) = tokio::join!(
            item.answer(&tui_body, |_| {}),
            item.answer(&gui_body, |_| {}),
        );
        let later = item
            .answer(&body("test.echo", "w1", "k1", "tui"), |_| {})
            .await;

        assert_eq!(
            (
                item.inner.runner.runs.load(Ordering::SeqCst),
                tui == gui,
                tui == later
            ),
            (1, true, true)
        );
        assert_eq!(
            json_of(&tui),
            json!({ "id": "k1", "status": "done", "exit": 0, "output": "echo w1" })
        );
    }

    #[tokio::test]
    async fn a_failed_action_runs_again_under_the_same_key() {
        let item = handle();
        let first = item
            .answer(&body("test.echo", "bad", "k", "tui"), |_| {})
            .await;
        let second = item
            .answer(&body("test.echo", "bad", "k", "tui"), |_| {})
            .await;

        assert_eq!(
            (
                item.inner.runner.runs.load(Ordering::SeqCst),
                json_of(&first)["status"].clone(),
                json_of(&second)["error"].clone()
            ),
            (2, json!("failed"), json!("exited with 1"))
        );
    }

    async fn ask(item: &ActionHandle<Fake>, key: &str) -> Reply {
        item.answer(&body("test.echo", "w1", key, "tui"), |_| {})
            .await
    }

    #[tokio::test]
    async fn the_oldest_key_is_forgotten_past_the_window() {
        let item = ActionHandle::new(
            ActionSection {
                kept: 1,
                ..ActionSection::default()
            },
            VERBS_UNDER_TEST,
            Fake::default(),
        );

        for key in ["a", "b", "a"] {
            ask(&item, key).await;
        }

        assert_eq!(item.inner.runner.runs.load(Ordering::SeqCst), 3);
    }

    #[tokio::test]
    async fn a_running_action_is_not_pushed_out_by_a_newer_key() {
        let item = ActionHandle::new(
            ActionSection {
                kept: 1,
                ..ActionSection::default()
            },
            VERBS_UNDER_TEST,
            Fake::default(),
        );

        tokio::join!(ask(&item, "a"), ask(&item, "b"), ask(&item, "a"));

        assert_eq!(item.inner.runner.runs.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn a_request_the_daemon_cannot_take_is_refused_before_anything_runs() {
        let item = handle();
        let schema =
            json!({ "schema": 2, "action": "test.echo", "idempotencyKey": "k", "clientId": "c" })
                .to_string();
        let replies = [
            item.answer(b"nonsense", |_| {}).await,
            item.answer(schema.as_bytes(), |_| {}).await,
            item.answer(&body("test.nope", "w1", "k", "c"), |_| {})
                .await,
            item.answer(&body("test.echo", "--force", "k", "c"), |_| {})
                .await,
        ];

        assert_eq!(
            (
                replies.iter().map(|reply| reply.status).collect::<Vec<_>>(),
                json_of(&replies[1])["error"].clone(),
                json_of(&replies[3])["error"].clone(),
                item.inner.runner.runs.load(Ordering::SeqCst),
            ),
            (
                vec![400, 400, 404, 422],
                json!("action schema 2 is not supported; this daemon speaks 1"),
                json!("test.echo: argument ws is not a plain name"),
                0
            )
        );
    }

    #[tokio::test]
    async fn the_end_of_an_action_is_published_for_every_frontend() {
        let item = handle();
        let seen = Mutex::new(Vec::new());

        item.answer(&body("test.echo", "w1", "k", "tui"), |key| {
            seen.lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(key.to_owned());
        })
        .await;

        assert_eq!(
            *seen.lock().unwrap_or_else(PoisonError::into_inner),
            vec!["action:test.echo".to_owned()]
        );
    }

    #[test]
    fn output_is_cut_from_the_front_on_a_character_boundary() {
        assert_eq!(
            [tail_of("abcdef", 3), tail_of("aéb", 2), tail_of("ab", 9)],
            ["def".to_owned(), "b".to_owned(), "ab".to_owned()]
        );
    }

    #[tokio::test]
    async fn the_child_runner_reports_an_exit_and_what_it_printed() {
        let dir = tempfile::tempdir().expect("tempdir");
        let script = dir.path().join("ob");

        std::fs::write(
            &script,
            "#!/bin/sh\necho \"$1 $OVERBRIDGE_ROOT\"\necho oops >&2\nexit 3\n",
        )
        .expect("script");
        let mut mode = std::fs::metadata(&script).expect("meta").permissions();

        std::os::unix::fs::PermissionsExt::set_mode(&mut mode, 0o755);
        std::fs::set_permissions(&script, mode).expect("chmod");
        let runner = ChildRunner {
            program: script.into_os_string(),
            root: dir.path().to_path_buf(),
        };
        let plan = Plan {
            argv: vec!["go".to_owned()],
            env: vec![],
        };
        let got = runner.run(&plan, Duration::from_secs(30)).await;

        assert_eq!(
            got,
            Outcome {
                exit: Some(3),
                output: format!("go {}\noops\n", dir.path().display()),
                error: None,
            }
        );
    }

    #[tokio::test]
    async fn a_program_that_cannot_start_is_a_failure_not_a_crash() {
        let runner = ChildRunner {
            program: OsString::from("/no/such/ob"),
            root: PathBuf::from("/"),
        };
        let got = runner
            .run(
                &Plan {
                    argv: vec![],
                    env: vec![],
                },
                Duration::from_secs(30),
            )
            .await;

        assert_eq!((got.exit, got.error.is_some()), (None, true));
    }
}
