//! `POST /v1/action` answered in obd: every mutation a frontend forwards.
//!
//! The body is an [`ob_action::Request`]. A refused request never runs; an accepted one runs once
//! per idempotency key through the installed [`Runner`] (the command line of the action, which the
//! daemon starts with [`ob_action::LOCAL_VAR`] set so it does not forward back), and its answer is
//! published on the event stream as `action:<id>`. The route exists only once [`ActionHandle`] is
//! installed, otherwise the upstream answers.

use ob_proto::state::{Standing, record_standing};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ob_action::{Begin, Ledger, Outcome, Request, Response, Snapshot, Status};
use serde_json::json;

use crate::handler::Reply;

/// The longest one action may run before it is stopped and answered as failed.
const RUN_LIMIT: Duration = Duration::from_secs(600);

/// How many idempotency keys the daemon remembers.
pub const LEDGER_CAPACITY: usize = 1024;

/// What a run printed and how it ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ran {
    pub ok: bool,
    pub output: String,
    pub error: String,
}

/// Runs one command line (the words from the command name on); blocking.
pub type Runner = Arc<dyn Fn(&[String], &Scene) -> Ran + Send + Sync>;

/// Where the caller stands: the folder and identity variables the command starts with.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Scene {
    pub cwd: Option<PathBuf>,
    pub env: Vec<(String, String)>,
}

impl Scene {
    fn of(request: &Request) -> Self {
        Self {
            cwd: request.cwd.as_ref().map(PathBuf::from),
            env: request
                .env
                .iter()
                .map(|(name, value)| (name.clone(), value.clone()))
                .collect(),
        }
    }
}

/// The runner that starts `base` plus the action's words as a child with [`ob_action::LOCAL_VAR`] set.
#[must_use]
pub fn command_runner(base: Vec<String>) -> Runner {
    Arc::new(move |words, scene| {
        let Some((program, lead)) = base.split_first() else {
            return Ran {
                ok: false,
                output: String::new(),
                error: "no command to run actions with".to_owned(),
            };
        };
        let mut command = Command::new(program);
        command
            .args(lead)
            .args(words)
            .env("OVERBRIDGE_CALLER", "daemon")
            .envs(scene.env.iter().map(|(name, value)| (name, value)))
            .env(ob_action::LOCAL_VAR, "1");
        if let Some(cwd) = &scene.cwd {
            command.current_dir(cwd);
        }
        run_limited(&mut command, RUN_LIMIT)
    })
}

/// Run `command`, keeping what it printed when it outlives `limit`: a removal says what it kept line by line.
fn run_limited(command: &mut Command, limit: Duration) -> Ran {
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).trim().to_owned();
    command.stdin(Stdio::null());

    match ob_spawn::run(command, &[], limit, ob_spawn::Group::Shared) {
        Ok(done) => Ran {
            ok: done.status.success() && !done.timed_out,
            output: text(&done.stdout),
            error: if done.timed_out {
                let said = text(&done.stderr);
                format!("{said}\nthe action timed out after {}s", limit.as_secs())
                    .trim()
                    .to_owned()
            } else {
                text(&done.stderr)
            },
        },
        Err(error) => Ran {
            ok: false,
            output: String::new(),
            error: error.to_string(),
        },
    }
}

/// Whether a human token is the daemon's own.
pub type Verifier = Arc<dyn Fn(&str) -> bool + Send + Sync>;

/// The action host: the ledger, the runner and, for human decisions, the check of the human token.
#[derive(Clone)]
pub struct ActionHandle {
    ledger: Arc<Mutex<Ledger>>,
    runner: Runner,
    human: Option<Verifier>,
    /// Where the ledger is kept between daemon runs, when it is.
    kept: Option<PathBuf>,
}

impl std::fmt::Debug for ActionHandle {
    fn fmt(&self, file: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        file.debug_struct("ActionHandle").finish_non_exhaustive()
    }
}

impl ActionHandle {
    #[must_use]
    pub fn new(runner: Runner) -> Self {
        Self {
            ledger: Arc::new(Mutex::new(Ledger::new(LEDGER_CAPACITY))),
            runner,
            human: None,
            kept: None,
        }
    }

    /// Keep the ledger in `path` (0600): what an earlier daemon recorded is loaded now, and every change is written back, so a
    /// restart never runs a key again. A file that cannot be read starts an empty ledger.
    #[must_use]
    pub fn with_ledger_file(mut self, path: PathBuf) -> Self {
        let snapshot = std::fs::read(&path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Snapshot>(&bytes).ok())
            .unwrap_or_default();

        self.ledger = Arc::new(Mutex::new(Ledger::restore(LEDGER_CAPACITY, snapshot)));
        self.kept = Some(path);
        self
    }

    /// Write the ledger down, under the lock so an older state never lands after a newer one.
    fn keep(&self, ledger: &Ledger) {
        let Some(path) = &self.kept else {
            return;
        };
        let written = serde_json::to_vec(&ledger.snapshot())
            .map_err(|error| error.to_string())
            .and_then(|bytes| {
                ob_fs::write_atomic_mode(path, &bytes, 0o600).map_err(|error| error.to_string())
            });

        if let Err(error) = written {
            tracing::warn!(%error, "the action ledger could not be kept; a restart may run a key again");
        }
    }

    /// Serve human decisions to a request that carries a token `verifier` accepts; without one they are refused.
    #[must_use]
    pub fn with_human(mut self, verifier: Verifier) -> Self {
        self.human = Some(verifier);
        self
    }
}

/// `inner`, with a person's ship request done here: it is signed into the inbox of a workspace that is running, and no command
/// line can ask for it.
#[must_use]
pub fn with_ship_requests(meta: PathBuf, inner: Runner) -> Runner {
    Arc::new(move |words, scene| {
        let [name, ws] = words else {
            return inner(words, scene);
        };
        if name != ob_action::Action::ShipRequest.name() {
            return inner(words, scene);
        }
        let error = ship_request(&meta, ws).err().unwrap_or_default();

        Ran {
            ok: error.is_empty(),
            output: String::new(),
            error,
        }
    })
}

/// `inner`, with a person's retry of a given-up message done here, so no command line can ask for it.
#[must_use]
pub fn with_inbox_retries(meta: PathBuf, inner: Runner) -> Runner {
    Arc::new(move |words, scene| {
        let [name, ws, id] = words else {
            return inner(words, scene);
        };
        if name != ob_action::Action::InboxRetry.name() {
            return inner(words, scene);
        }
        let error = ob_fs::inbox::retry(&meta, ws, id, &ob_fs::SystemPace)
            .err()
            .map_or_else(String::new, |why| why.to_string());

        Ran {
            ok: error.is_empty(),
            output: String::new(),
            error,
        }
    })
}

/// `inner`, with a person's decision on a review finding done here, so no command line can ask for it.
#[must_use]
pub fn with_finding_decisions(meta: PathBuf, inner: Runner) -> Runner {
    Arc::new(move |words, scene| {
        let [name, ws, id, outcome] = words else {
            return inner(words, scene);
        };
        if name != ob_action::Action::FindingDecide.name() {
            return inner(words, scene);
        }
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| {
                u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
            });
        let error = ob_findings::human::decide(&meta, ws, now, id, outcome == "actioned")
            .err()
            .map_or_else(String::new, |why| why.to_string());

        Ran {
            ok: error.is_empty(),
            output: String::new(),
            error,
        }
    })
}

pub type AgentStopper = Arc<dyn Fn(&str) -> Result<(), String> + Send + Sync>;

/// `inner`, with a person's agent stop done here: the session is signalled, so it stays down and the workspace stays.
#[must_use]
pub fn with_agent_stops(stopper: AgentStopper, inner: Runner) -> Runner {
    Arc::new(move |words, scene| {
        let [name, ws] = words else {
            return inner(words, scene);
        };
        if name != ob_action::Action::AgentStop.name() {
            return inner(words, scene);
        }
        let error = stopper(ws).err().unwrap_or_default();

        Ran {
            ok: error.is_empty(),
            output: String::new(),
            error,
        }
    })
}

pub type ThreadWriter = Arc<dyn Fn(ThreadWrite<'_>) -> Result<(), String> + Send + Sync>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThreadWrite<'a> {
    Reply {
        thread: &'a str,
        body: &'a str,
    },
    Resolve {
        thread: &'a str,
    },
    /// The checked arguments of a `pending-comment` action, as JSON.
    Pending {
        args: &'a str,
    },
    Submit {
        repo: &'a str,
        number: &'a str,
        event: &'a str,
        body: &'a str,
    },
}

#[must_use]
pub fn with_thread_writes(writer: ThreadWriter, inner: Runner) -> Runner {
    Arc::new(move |words, scene| {
        let write = match words {
            [name, thread, body] if name == ob_action::Action::ThreadReply.name() => {
                ThreadWrite::Reply { thread, body }
            }
            [name, thread] if name == ob_action::Action::ThreadResolve.name() => {
                ThreadWrite::Resolve { thread }
            }
            [name, args] if name == ob_action::Action::PendingComment.name() => {
                ThreadWrite::Pending { args }
            }
            [name, repo, number, event, body]
                if name == ob_action::Action::PendingSubmit.name() =>
            {
                ThreadWrite::Submit {
                    repo,
                    number,
                    event,
                    body,
                }
            }
            _ => return inner(words, scene),
        };
        let error = writer(write).err().unwrap_or_default();

        Ran {
            ok: error.is_empty(),
            output: String::new(),
            error,
        }
    })
}

#[must_use]
pub fn with_binding_runs(root: PathBuf, own: Vec<String>, inner: Runner) -> Runner {
    Arc::new(move |words, scene| {
        let [name, key, digest, id, url, repo, repos, typed @ ..] = words else {
            return inner(words, scene);
        };
        if name != ob_action::Action::BindingRun.name() {
            return inner(words, scene);
        }
        let host = ob_bindings_run::Host {
            root: &root,
            own: &own,
        };
        let row = Row {
            id,
            url,
            repo,
            repos,
        };
        let done = binding_run(host, key, digest, &row, typed.first().map(String::as_str));

        Ran {
            ok: done.ok,
            output: if done.ok {
                done.message.clone()
            } else {
                String::new()
            },
            error: if done.ok { String::new() } else { done.message },
        }
    })
}

struct Row<'a> {
    id: &'a str,
    url: &'a str,
    repo: &'a str,
    repos: &'a str,
}

// obd runs the binding itself: a CLI path would let an agent run it without the human token
fn binding_run(
    host: ob_bindings_run::Host<'_>,
    key: &str,
    digest: &str,
    row: &Row<'_>,
    typed: Option<&str>,
) -> ob_bindings::Outcome {
    // A chord has more than one character, and its row's id names the focused workspace.
    let window = key.len() > 1;
    let pr = row
        .id
        .strip_prefix('#')
        .and_then(|number| number.parse::<u64>().ok());
    let pane = match (window, pr) {
        (true, _) => ob_bindings::BindingPane::Window,
        (false, Some(_)) => ob_bindings::BindingPane::Prs,
        (false, None) => ob_bindings::BindingPane::Tickets,
    };
    let (list, fault) = ob_bindings_run::load(host.root, pane);
    let found = ob_bindings::binding_for(&list, key)
        .filter(|binding| ob_bindings_run::digest(binding) == digest);
    let Some(binding) = found else {
        return ob_bindings::Outcome {
            ok: false,
            message: fault.unwrap_or_else(|| {
                format!(
                    "the binding on '{key}' changed since it was shown. Press r to read it again"
                )
            }),
        };
    };
    let found = match (window, pr) {
        (true, _) => Ok(ob_bindings::BindingTarget {
            name: Some(row.id.to_owned()).filter(|ws| !ws.is_empty()),
            ..ob_bindings::BindingTarget::default()
        }),
        (false, Some(number)) => {
            ob_bindings_run::pr_row_target(host.root, number, row.url, row.repo, row.repos)
        }
        (false, None) => {
            let named = if row.repos.is_empty() {
                row.repo
            } else {
                row.repos
            };
            let repos: Vec<String> = named.split(',').map(str::to_owned).collect();
            ob_bindings_run::row_target(host.root, row.id, row.url, row.repo, &repos)
        }
    };

    let target = match found {
        Ok(target) => target,
        Err(fault) => {
            return ob_bindings::Outcome {
                ok: false,
                message: format!("{}: {fault}", binding.label),
            };
        }
    };

    match ob_bindings_run::start(host, binding, &target, typed) {
        ob_bindings_run::Started::Done(done) => done,
        ob_bindings_run::Started::Running(run) => run.wait(),
    }
}

fn ship_request(meta: &Path, ws: &str) -> Result<(), String> {
    let bytes =
        std::fs::read(meta.join("state.json")).map_err(|error| format!("state.json: {error}"))?;
    let state: serde_json::Value =
        serde_json::from_slice(&bytes).map_err(|error| format!("state.json: {error}"))?;
    let record = state
        .get("workspaces")
        .and_then(|all| all.get(ws))
        .ok_or_else(|| format!("there is no workspace {ws}"))?;

    if record.get("iceboxed").is_some() {
        let held = record
            .as_object()
            .and_then(|record| record_standing(record, |armada| ob_fs::armada_items(meta, armada)))
            .unwrap_or(Standing::Iceboxed)
            .phrase();

        return Err(format!("{ws} is {held}, so no agent is running"));
    }

    // the human token already proved a person, whatever process started obd
    ob_inbox::store::push_typed(meta, ws, ob_action::SHIP_PROMPT, &ob_fs::SystemPace)
        .map(drop)
        .ok_or_else(|| format!("could not write {ws}'s inbox"))
}

/// Compare without stopping at the first difference, so the time taken does not tell how much of a guess was right.
fn same_secret(left: &str, right: &str) -> bool {
    left.len() == right.len()
        && left
            .bytes()
            .zip(right.bytes())
            .fold(0_u8, |seen, (one, two)| seen | (one ^ two))
            == 0
}

/// The verifier of the token in `path`, read on every call so a replaced token takes effect at once.
#[must_use]
pub fn token_verifier(path: PathBuf) -> Verifier {
    Arc::new(move |given| {
        std::fs::read_to_string(&path)
            .is_ok_and(|stored| !stored.trim().is_empty() && same_secret(stored.trim(), given))
    })
}

/// Make sure `path` holds a human token (0600), creating one when it is missing.
///
/// # Errors
/// The token could not be generated or written.
pub fn ensure_token(path: &Path) -> std::io::Result<()> {
    if std::fs::read_to_string(path).is_ok_and(|stored| !stored.trim().is_empty()) {
        return Ok(());
    }
    let mut bytes = [0_u8; 32];
    getrandom::fill(&mut bytes).map_err(|error| std::io::Error::other(error.to_string()))?;
    let token = ob_fs::hex(&bytes);

    ob_fs::write_atomic_mode(path, token.as_bytes(), 0o600)
        .map_err(|error| std::io::Error::other(error.to_string()))
}

fn response_reply(response: &Response) -> Reply {
    Reply::json(200, &json!(response))
}

const fn running(id: String) -> Response {
    Response {
        id,
        status: Status::Running,
        output: String::new(),
        error: String::new(),
    }
}

/// A human decision runs only for a request whose token the daemon vouches for.
fn human_gate(
    handle: &ActionHandle,
    action: ob_action::Action,
    request: &Request,
) -> Result<(), ob_action::Refusal> {
    if !action.needs_human() {
        return Ok(());
    }
    let vouched = match (&handle.human, request.human_token.as_deref()) {
        (Some(verify), Some(token)) => verify(token),
        _ => false,
    };

    if vouched {
        Ok(())
    } else {
        Err(ob_action::Refusal {
            status: 403,
            error: format!("{} needs the human token", action.name()),
        })
    }
}

/// Claim `key` in the ledger; the lock is held no longer than the claim.
fn claim(handle: &ActionHandle, key: &str) -> Result<Begin, ()> {
    handle
        .ledger
        .lock()
        .map(|mut ledger| {
            let begun = ledger.begin(key);

            if matches!(begun, Begin::Fresh(_)) {
                handle.keep(&ledger);
            }
            begun
        })
        .map_err(|_poisoned| ())
}

#[must_use]
/// Answer one request, blocking until its command ends; the second value is the event key to publish when it ran.
pub fn answer(handle: &ActionHandle, bytes: &[u8]) -> (Reply, Option<String>) {
    let Ok(request) = serde_json::from_slice::<Request>(bytes) else {
        return (
            Reply::json(400, &json!({ "error": "expected an action request" })),
            None,
        );
    };
    let words = match ob_action::refuse(&request).and_then(|action| {
        human_gate(handle, action, &request)?;
        ob_action::argv(action, &request.args)
    }) {
        Ok(words) => words,
        Err(refusal) => {
            return (
                Reply::json(refusal.status, &json!({ "error": refusal.error })),
                None,
            );
        }
    };
    let id = match claim(handle, &request.idempotency_key) {
        Ok(Begin::Fresh(id)) => id,
        Ok(Begin::Seen(Outcome::Done(first))) => return (response_reply(&first), None),
        Ok(Begin::Seen(Outcome::Running(id))) => return (response_reply(&running(id)), None),
        Err(()) => {
            return (
                Reply::json(500, &json!({ "error": "action ledger poisoned" })),
                None,
            );
        }
    };
    let scene = Scene::of(&request);
    // a runner that panics still answers, or its key would stay running for every retry
    let ran = catch_unwind(AssertUnwindSafe(|| (handle.runner)(&words, &scene))).unwrap_or_else(
        |_panic| Ran {
            ok: false,
            output: String::new(),
            error: "the action stopped unexpectedly".to_owned(),
        },
    );
    let response = Response {
        id: id.clone(),
        status: if ran.ok { Status::Ok } else { Status::Failed },
        output: ran.output,
        error: ran.error,
    };
    if let Ok(mut ledger) = handle.ledger.lock() {
        ledger.finish(&request.idempotency_key, response.clone());
        handle.keep(&ledger);
    }
    (response_reply(&response), Some(format!("action:{id}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use serde_json::{Value, json};
    use std::os::unix::fs::PermissionsExt as _;
    use std::sync::atomic::{AtomicUsize, Ordering};

    type Seen = Arc<Mutex<Vec<Vec<String>>>>;

    /// A runner that counts its runs and records the words it was given: the process boundary is the only fake.
    fn counting() -> (ActionHandle, Arc<AtomicUsize>, Seen) {
        let runs = Arc::new(AtomicUsize::new(0));
        let seen = Arc::new(Mutex::new(Vec::new()));
        let (count, log) = (Arc::clone(&runs), Arc::clone(&seen));
        let runner: Runner = Arc::new(move |words, _scene| {
            count.fetch_add(1, Ordering::SeqCst);
            log.lock().unwrap().push(words.to_vec());
            Ran {
                ok: true,
                output: "done\n".to_owned(),
                error: String::new(),
            }
        });
        (ActionHandle::new(runner), runs, seen)
    }

    fn body(client: &str, key: &str, version: u32) -> Vec<u8> {
        serde_json::to_vec(&json!({
            "version": version,
            "action": "icebox",
            "args": { "workspace": "w1" },
            "idempotencyKey": key,
            "clientId": client,
        }))
        .unwrap()
    }

    fn parsed(reply: &Reply) -> Value {
        serde_json::from_str(&reply.body).unwrap()
    }

    #[test]
    fn a_run_past_its_limit_keeps_what_it_printed() {
        let mut command = Command::new("sh");
        command.args(["-c", "echo 'kept w-5: iceboxed'; exec sleep 30"]);

        let ran = run_limited(&mut command, Duration::from_secs(1));

        assert_eq!(
            (ran.ok, ran.output.as_str(), ran.error.as_str()),
            (false, "kept w-5: iceboxed", "the action timed out after 1s")
        );
    }

    #[test]
    fn a_thread_write_reaches_the_writer_and_never_a_command() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let kept = Arc::clone(&seen);
        let writer: ThreadWriter = Arc::new(move |write| {
            kept.lock().expect("lock").push(format!("{write:?}"));
            Err("GitHub said no".to_owned())
        });
        let never: Runner = Arc::new(|words, _| panic!("ran a command: {words:?}"));
        let runner = with_thread_writes(writer, never);
        let words = ["thread-reply", "T1", "done"].map(str::to_owned);

        let ran = runner(&words, &Scene::default());

        assert_eq!(
            (
                ran.ok,
                ran.error.as_str(),
                seen.lock().expect("lock").clone()
            ),
            (
                false,
                "GitHub said no",
                vec![r#"Reply { thread: "T1", body: "done" }"#.to_owned()]
            )
        );
    }

    #[test]
    fn a_binding_runs_only_as_the_root_config_named_it_when_it_was_shown() {
        let root = tempfile::tempdir().unwrap();
        let config = |command: &str| {
            std::fs::write(
                root.path().join("config.yml"),
                format!("bindings:\n  tickets:\n    N:\n      label: note\n      run: {command}\n"),
            )
            .unwrap();
        };
        config("touch ran");
        let (list, _) = ob_bindings_run::load(root.path(), ob_bindings::BindingPane::Tickets);
        let shown = ob_bindings_run::digest(&list[0]);
        let never: Runner = Arc::new(|_, _| Ran {
            ok: false,
            output: String::new(),
            error: "fell through".to_owned(),
        });
        let runner = with_binding_runs(root.path().to_path_buf(), Vec::new(), never);
        let press = || {
            let words = ["binding-run", "N", &shown, "7", "", "app", ""].map(str::to_owned);
            let ran = runner(&words, &Scene::default());
            (ran.ok, ran.error, root.path().join("ran").exists())
        };

        config("touch other");
        let changed = press();
        config("touch ran");
        let same = press();

        let refused = "the binding on 'N' changed since it was shown. Press r to read it again";
        assert_eq!(changed, (false, refused.to_owned(), false));
        assert_eq!(same, (true, String::new(), true));
    }

    #[test]
    fn a_pr_key_runs_the_prs_binding_for_that_pr() {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(
            root.path().join("config.yml"),
            "bindings:\n  prs:\n    C:\n      label: note\n      run: printf %s \"$OVERBRIDGE_PR\" > ran\n",
        )
        .unwrap();
        let (list, _) = ob_bindings_run::load(root.path(), ob_bindings::BindingPane::Prs);
        let shown = ob_bindings_run::digest(&list[0]);
        let never: Runner = Arc::new(|_, _| Ran {
            ok: false,
            output: String::new(),
            error: "fell through".to_owned(),
        });
        let runner = with_binding_runs(root.path().to_path_buf(), Vec::new(), never);
        let words = ["binding-run", "C", &shown, "#12", "u", "acme/app", "feat"].map(str::to_owned);

        let ran = runner(&words, &Scene::default());

        assert_eq!(
            (
                ran.error,
                std::fs::read_to_string(root.path().join("ran")).ok()
            ),
            (String::new(), Some("12".to_owned()))
        );
    }

    #[test]
    fn a_window_chord_runs_with_the_focused_workspace_as_its_name() {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(
            root.path().join("config.yml"),
            "bindings:\n  gui:\n    alt-g:\n      label: note\n      run: printf %s \"$OVERBRIDGE_NAME\" > ran\n",
        )
        .unwrap();
        let (list, _) = ob_bindings_run::load(root.path(), ob_bindings::BindingPane::Window);
        let shown = ob_bindings_run::digest(&list[0]);
        let never: Runner = Arc::new(|_, _| Ran {
            ok: false,
            output: String::new(),
            error: "fell through".to_owned(),
        });
        let runner = with_binding_runs(root.path().to_path_buf(), Vec::new(), never);
        let words = ["binding-run", "alt-g", &shown, "w1", "", "", ""].map(str::to_owned);

        let ran = runner(&words, &Scene::default());

        assert_eq!(
            (
                ran.error,
                std::fs::read_to_string(root.path().join("ran")).ok()
            ),
            (String::new(), Some("w1".to_owned()))
        );
    }

    #[test]
    fn two_clients_with_one_key_cause_one_effect() {
        let (handle, runs, seen) = counting();
        let (first, key) = answer(&handle, &body("gui", "k1", 1));
        let (second, again) = answer(&handle, &body("tui", "k1", 1));

        assert_eq!(runs.load(Ordering::SeqCst), 1);
        assert_eq!(seen.lock().unwrap().clone(), vec![vec!["icebox", "w1"]]);
        assert_eq!(parsed(&first), parsed(&second));
        assert_eq!(parsed(&first)["status"], "ok");
        assert_eq!(key, Some("action:act-1".to_owned()));
        assert_eq!(again, None);
    }

    #[test]
    fn two_frontends_killing_one_workspace_begin_one_removal() {
        let (handle, runs, seen) = counting();
        let kill = |client: &str| {
            serde_json::to_vec(&json!({
                "version": 1,
                "action": "rm",
                "args": { "workspace": "w1", "begin": true, "cause": "kill" },
                "idempotencyKey": "kill-w1",
                "clientId": client,
            }))
            .unwrap()
        };
        let (gui, _key) = answer(&handle, &kill("gui"));
        let (tui, again) = answer(&handle, &kill("tui"));

        assert_eq!(runs.load(Ordering::SeqCst), 1);
        assert_eq!(
            seen.lock().unwrap().clone(),
            vec![vec!["rm", "w1", "--begin", "--cause", "kill"]]
        );
        assert_eq!((parsed(&gui), again), (parsed(&tui), None));
    }

    #[test]
    fn a_restarted_daemon_never_runs_a_finished_key_again() -> Result<(), Box<dyn std::error::Error>>
    {
        let dir = tempfile::tempdir()?;
        let file = dir.path().join(ob_action::LEDGER_FILE);
        let (before, runs, _seen) = counting();
        let before = before.with_ledger_file(file.clone());
        let (first, _key) = answer(&before, &body("gui", "k1", 1));

        let (after, reruns, _seen) = counting();
        let after = after.with_ledger_file(file.clone());
        let (second, again) = answer(&after, &body("tui", "k1", 1));

        assert_eq!(
            (runs.load(Ordering::SeqCst), reruns.load(Ordering::SeqCst)),
            (1, 0)
        );
        assert_eq!(parsed(&first), parsed(&second));
        assert_eq!(again, None);
        let (fresh, _key) = answer(&after, &body("tui", "k2", 1));
        assert_eq!(parsed(&fresh)["id"], "act-2");
        assert_eq!(
            std::fs::metadata(&file)?.permissions().mode() & 0o777,
            0o600
        );

        Ok(())
    }

    #[test]
    fn a_ledger_file_that_is_garbled_starts_empty() -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let file = dir.path().join(ob_action::LEDGER_FILE);
        std::fs::write(&file, "{not json")?;
        let (handle, runs, _seen) = counting();
        let handle = handle.with_ledger_file(file);

        drop(answer(&handle, &body("gui", "k1", 1)));

        assert_eq!(runs.load(Ordering::SeqCst), 1);

        Ok(())
    }

    #[test]
    fn the_command_runs_where_and_as_the_caller_stands() {
        let stood: Arc<Mutex<Option<Scene>>> = Arc::new(Mutex::new(None));
        let keep = Arc::clone(&stood);
        let runner: Runner = Arc::new(move |_words, scene| {
            *keep.lock().unwrap() = Some(scene.clone());
            Ran {
                ok: true,
                output: String::new(),
                error: String::new(),
            }
        });
        let handle = ActionHandle::new(runner);
        let mut sent: Value = serde_json::from_slice(&body("gui", "k1", 1)).unwrap();
        sent["cwd"] = json!("/ws/app");
        sent["env"] = json!({ "OVERBRIDGE_NAME": "w1" });

        let (reply, _key) = answer(&handle, sent.to_string().as_bytes());

        assert_eq!(reply.status, 200);
        assert_eq!(
            stood.lock().unwrap().clone(),
            Some(Scene {
                cwd: Some(PathBuf::from("/ws/app")),
                env: vec![("OVERBRIDGE_NAME".to_owned(), "w1".to_owned())],
            })
        );
    }

    #[test]
    fn a_new_key_runs_again() {
        let (handle, runs, _seen) = counting();
        drop(answer(&handle, &body("gui", "k1", 1)));
        drop(answer(&handle, &body("gui", "k2", 1)));
        assert_eq!(runs.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn a_schema_mismatch_is_refused_and_runs_nothing() {
        let (handle, runs, _seen) = counting();
        let (reply, key) = answer(&handle, &body("gui", "k1", 9));
        assert_eq!(reply.status, 409);
        assert_eq!(
            parsed(&reply)["error"],
            "action schema version mismatch: server 1, client 9"
        );
        assert_eq!((runs.load(Ordering::SeqCst), key), (0, None));
    }

    #[test]
    fn a_failed_run_is_reported_and_remembered() {
        let runner: Runner = Arc::new(|_words, _scene| Ran {
            ok: false,
            output: String::new(),
            error: "no such workspace".to_owned(),
        });
        let handle = ActionHandle::new(runner);
        let (first, _key) = answer(&handle, &body("gui", "k1", 1));
        let (second, _again) = answer(&handle, &body("tui", "k1", 1));
        assert_eq!(parsed(&first)["status"], "failed");
        assert_eq!(parsed(&first), parsed(&second));
        assert_eq!(parsed(&first)["error"], "no such workspace");
    }

    #[test]
    fn a_runner_that_panics_is_answered_failed_and_remembered() {
        let runner: Runner = Arc::new(|_words, _scene| panic!("boom"));
        let handle = ActionHandle::new(runner);
        let (first, _key) = answer(&handle, &body("gui", "k1", 1));
        let (second, _again) = answer(&handle, &body("tui", "k1", 1));
        assert_eq!(parsed(&first)["status"], "failed");
        assert_eq!(parsed(&first), parsed(&second));
    }

    fn human_body(token: Option<&str>) -> Vec<u8> {
        serde_json::to_vec(&json!({
            "version": 1,
            "action": "request-deny",
            "args": { "id": "ab12", "digest": "d1" },
            "idempotencyKey": "k9",
            "clientId": "gui",
            "humanToken": token,
        }))
        .unwrap()
    }

    #[test]
    fn an_inbox_retry_without_the_human_token_is_refused() {
        let (plain, runs, _seen) = counting();
        let handle = plain.with_human(Arc::new(|given| given == "s3cret"));
        let body = serde_json::to_vec(&json!({
            "version": 1,
            "action": "inbox-retry",
            "args": { "workspace": "w1", "id": "check-result-1" },
            "idempotencyKey": "k7",
            "clientId": "agent",
        }))
        .unwrap();

        let (reply, _key) = answer(&handle, &body);

        println!("inbox-retry, no token: {} {}", reply.status, parsed(&reply));
        assert_eq!((reply.status, runs.load(Ordering::SeqCst)), (403, 0));
    }

    #[test]
    fn a_human_decision_runs_only_with_the_daemons_token() {
        let (plain, runs, seen) = counting();
        let handle = plain.with_human(Arc::new(|given| given == "s3cret"));

        let refused: Vec<u16> = [None, Some("guess")]
            .into_iter()
            .map(|token| answer(&handle, &human_body(token)).0.status)
            .collect();
        assert_eq!(refused, vec![403, 403]);
        assert_eq!(runs.load(Ordering::SeqCst), 0);

        let (reply, _key) = answer(&handle, &human_body(Some("s3cret")));
        assert_eq!(reply.status, 200);
        assert_eq!(
            seen.lock().unwrap().clone(),
            vec![vec!["request", "deny-shown", "ab12", "d1"]]
        );
    }

    fn decision_from(client: &str, token: &str) -> Vec<u8> {
        serde_json::to_vec(&json!({
            "version": 1,
            "action": "request-approve",
            "args": { "id": "ab12", "digest": "d1", "workspace": true },
            "idempotencyKey": "decide-ab12-d1",
            "clientId": client,
            "humanToken": token,
        }))
        .unwrap()
    }

    #[test]
    fn a_gui_and_a_tui_deciding_one_request_run_it_once_and_both_see_the_answer() {
        let (plain, runs, seen) = counting();
        let handle = plain.with_human(Arc::new(|given| given == "s3cret"));

        let (gui, _key) = answer(&handle, &decision_from("gui-1", "s3cret"));
        let (tui, again) = answer(&handle, &decision_from("tui-7", "s3cret"));

        assert_eq!(runs.load(Ordering::SeqCst), 1);
        assert_eq!(
            seen.lock().unwrap().clone(),
            vec![vec![
                "request",
                "approve-shown",
                "ab12",
                "d1",
                "--workspace"
            ]]
        );
        assert_eq!(parsed(&gui), parsed(&tui));
        assert_eq!(parsed(&tui)["status"], "ok");
        assert_eq!(again, None);
    }

    #[test]
    fn a_daemon_without_a_token_refuses_every_human_decision() {
        let (handle, runs, _seen) = counting();
        assert_eq!(answer(&handle, &human_body(Some("anything"))).0.status, 403);
        assert_eq!(runs.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn the_token_file_is_made_once_and_checked() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("token");
        ensure_token(&path).unwrap();
        let first = std::fs::read_to_string(&path).unwrap();
        ensure_token(&path).unwrap();

        assert_eq!(std::fs::read_to_string(&path).unwrap(), first);
        assert_eq!(first.len(), 64);
        let verify = token_verifier(path);
        assert_eq!(
            (verify(&first), verify("nope"), verify("")),
            (true, false, false)
        );
    }

    #[test]
    fn garbage_is_a_400() {
        let (handle, _runs, _seen) = counting();
        assert_eq!(answer(&handle, b"nope").0.status, 400);
    }

    #[test]
    fn a_stop_is_done_here_and_any_other_action_runs_its_command() {
        let inner: Runner = Arc::new(|_, _| Ran {
            ok: false,
            output: String::new(),
            error: "ran a command".to_owned(),
        });
        let stopper: AgentStopper = Arc::new(|ws| Err(format!("stopped {ws}")));
        let runner = with_agent_stops(stopper, inner);
        let ran = |words: [&str; 2]| runner(&words.map(str::to_owned), &Scene::default()).error;

        assert_eq!(
            [ran(["agent-stop", "w1"]), ran(["thaw", "w1"])],
            ["stopped w1".to_owned(), "ran a command".to_owned()]
        );
    }

    #[rstest::rstest]
    #[case::running("w1", "")]
    #[case::iceboxed("w2", "w2 is iceboxed, so no agent is running")]
    #[case::unknown("../w3", "there is no workspace ../w3")]
    fn a_ship_request_is_signed_only_for_a_running_workspace(
        #[case] ws: &str,
        #[case] error: &str,
    ) {
        let meta = tempfile::tempdir().unwrap();
        std::fs::write(
            meta.path().join("state.json"),
            r#"{"workspaces":{"w1":{},"w2":{"iceboxed":{}}}}"#,
        )
        .unwrap();
        std::fs::write(meta.path().join(ob_action::HUMAN_TOKEN_FILE), "s3cret").unwrap();
        // a ship request that fell through to a command would answer with this
        let never: Runner = Arc::new(|_, _| Ran {
            ok: false,
            output: String::new(),
            error: "ran a command".to_owned(),
        });
        let words = ["ship-request", ws].map(str::to_owned);

        let ran = with_ship_requests(meta.path().to_owned(), never)(&words, &Scene::default());

        assert_eq!(ran.error, error);
        assert_eq!(
            ob_inbox::take_unread(
                meta.path(),
                ws,
                ob_fs::inbox::Delivery {
                    limit: 1000,
                    now_ms: 9,
                    route: &|_| ob_fs::inbox::Route::ToolCall
                },
                &ob_fs::SystemPace
            )
            .unwrap()
            .is_some_and(|text| text.starts_with(ob_inbox::VERIFIED_SHIP)),
            error.is_empty()
        );
    }

    #[test]
    fn a_retry_clears_the_give_up_of_a_stuck_message_only_once() {
        let meta = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(meta.path().join("inbox")).unwrap();
        std::fs::write(
            ob_fs::inbox::path(meta.path(), "w1"),
            r#"{"events":[{"id":"a","category":"check-result","priority":3,"atMs":1,"summary":"s","body":"b","attempts":8,"gaveUpAtMs":2}]}"#,
        )
        .unwrap();
        let never: Runner = Arc::new(|_, _| Ran {
            ok: false,
            output: String::new(),
            error: "ran a command".to_owned(),
        });
        let runner = with_inbox_retries(meta.path().to_owned(), never);
        let retry = || {
            let words = ["inbox-retry", "w1", "a"].map(str::to_owned);

            runner(&words, &Scene::default()).error
        };

        assert_eq!(ob_fs::inbox::stuck_count(meta.path(), "w1"), 1);
        assert_eq!(retry(), "");
        assert_eq!(
            (
                ob_fs::inbox::stuck_count(meta.path(), "w1"),
                ob_fs::inbox::waking(meta.path(), "w1").len(),
            ),
            (0, 1)
        );
        assert!(
            ob_fs::inbox::waking(meta.path(), "w1")[0].at_ms > 1,
            "a retried old message counts from the retry"
        );
        assert_eq!(retry(), "that message is not waiting for a retry");
    }
}
