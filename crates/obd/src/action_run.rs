//! `POST /v1/action` answered in obd: every mutation a frontend forwards.
//!
//! The body is an [`ob_action::Request`]. A refused request never runs; an accepted one runs once per idempotency key
//! through the installed [`Runner`] (the command line of the action, which the daemon starts with
//! [`ob_action::LOCAL_VAR`] set so it does not forward back), and its answer is published on the event stream as
//! `action:<id>`. The route exists only once [`ActionHandle`] is installed, otherwise the TS server answers.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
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
            .envs(scene.env.iter().map(|(name, value)| (name, value)))
            .env(ob_action::LOCAL_VAR, "1");
        if let Some(cwd) = &scene.cwd {
            command.current_dir(cwd);
        }
        match ob_spawn::capture(&mut command, RUN_LIMIT) {
            Ok(done) => Ran {
                ok: done.success,
                output: done.stdout,
                error: done.stderr,
            },
            Err(error) => Ran {
                ok: false,
                output: String::new(),
                error: error.to_string(),
            },
        }
    })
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
    kept: Option<Arc<Kept>>,
    /// The root whose workspace folders a carried identity must stand in; without it no identity is carried.
    root: Option<PathBuf>,
}

/// The ledger file and the order its writes land in: a newer snapshot is never overwritten by an older one.
struct Kept {
    path: PathBuf,
    /// Numbers each snapshot, taken under the ledger lock.
    taken: AtomicU64,
    /// The number of the snapshot last written; the file is written holding this lock, outside the ledger lock.
    written: Mutex<u64>,
}

/// A snapshot taken under the ledger lock, written after it is released.
struct Pending {
    number: u64,
    bytes: Vec<u8>,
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
            root: None,
        }
    }

    /// Vouch for carried identities under `root`: a name is accepted only from its own folder there.
    #[must_use]
    pub fn with_root(mut self, root: PathBuf) -> Self {
        self.root = Some(root);
        self
    }

    /// Keep the ledger in `path` (0600): what an earlier daemon recorded is loaded now, and every change is written back, so a
    /// restart never runs a key again. A file that cannot be read starts an empty ledger.
    #[must_use]
    pub fn with_ledger_file(mut self, path: PathBuf) -> Self {
        let snapshot = std::fs::read(&path).map_or_else(
            |_missing| Snapshot::default(),
            |bytes| {
                serde_json::from_slice::<Snapshot>(&bytes).unwrap_or_else(|error| {
                    // keep the unreadable file for a person to look at: the next claim would overwrite it
                    let aside = path.with_extension("json.bad");
                    tracing::warn!(%error, file = %path.display(), aside = %aside.display(), "the action ledger is unreadable; starting empty");
                    drop(std::fs::rename(&path, &aside));
                    Snapshot::default()
                })
            },
        );

        self.ledger = Arc::new(Mutex::new(Ledger::restore(LEDGER_CAPACITY, snapshot)));
        self.kept = Some(Arc::new(Kept {
            path,
            taken: AtomicU64::new(0),
            written: Mutex::new(0),
        }));
        self
    }

    /// Serialise the ledger while the caller holds its lock; none when it is not kept.
    fn take(&self, ledger: &Ledger) -> Option<Pending> {
        let kept = self.kept.as_ref()?;
        let bytes = serde_json::to_vec(&ledger.snapshot()).ok()?;

        Some(Pending {
            number: kept.taken.fetch_add(1, Ordering::SeqCst).saturating_add(1),
            bytes,
        })
    }

    /// Write a snapshot taken by `take`, after the ledger lock is released. A snapshot older than the one on disk is dropped.
    fn write(&self, pending: Option<Pending>) -> Result<(), String> {
        let (Some(kept), Some(pending)) = (&self.kept, pending) else {
            return Ok(());
        };
        let Ok(mut last) = kept.written.lock() else {
            return Err("the ledger writer is poisoned".to_owned());
        };

        if pending.number < *last {
            return Ok(());
        }
        ob_fs::write_atomic_mode(&kept.path, &pending.bytes, 0o600)
            .map_err(|error| error.to_string())?;
        *last = pending.number;

        Ok(())
    }

    /// Serve human decisions to a request that carries a token `verifier` accepts; without one they are refused.
    #[must_use]
    pub fn with_human(mut self, verifier: Verifier) -> Self {
        self.human = Some(verifier);
        self
    }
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
    let token: String = bytes
        .iter()
        .flat_map(|byte| [byte >> 4, byte & 0x0f])
        .filter_map(|nibble| char::from_digit(u32::from(nibble), 16))
        .collect();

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
/// The caller's folder must exist, and a carried identity must stand where the guard would let it: a workspace name in its own
/// folder under the root, an orchestration tab at the root itself. Otherwise a caller could act as another workspace.
fn check_scene(handle: &ActionHandle, request: &Request) -> Result<(), String> {
    let cwd = request
        .cwd
        .as_deref()
        .map(|dir| {
            std::fs::canonicalize(dir)
                .ok()
                .filter(|real| real.is_dir())
                .ok_or_else(|| format!("cwd {dir} is not a folder"))
        })
        .transpose()?;
    let name = request.env.get("OVERBRIDGE_NAME");
    let tab = request.env.get("OVERBRIDGE_TAB");

    if name.is_none() && tab.is_none() {
        return Ok(());
    }
    let root = handle
        .root
        .as_ref()
        .and_then(|root| std::fs::canonicalize(root).ok())
        .ok_or("this daemon cannot vouch for a workspace identity")?;
    let cwd = cwd.ok_or("an identity needs the folder it stands in")?;

    match (name, tab) {
        (Some(name), None) => cwd
            .strip_prefix(&root)
            .ok()
            .and_then(|rest| rest.components().next())
            .is_some_and(|first| first.as_os_str() == name.as_str())
            .then_some(())
            .ok_or_else(|| format!("{name} does not stand in its own folder")),
        (None, Some(tab)) => (cwd == root)
            .then_some(())
            .ok_or_else(|| format!("tab {tab} speaks only from the root folder")),
        (Some(_), Some(_)) => Err("a request names a workspace or a tab, not both".to_owned()),
        (None, None) => Ok(()),
    }
}

fn claim(handle: &ActionHandle, key: &str) -> Result<Begin, ()> {
    let (begun, pending) = {
        let Ok(mut ledger) = handle.ledger.lock() else {
            return Err(());
        };
        let begun = ledger.begin(key);
        let pending = matches!(begun, Begin::Fresh(_))
            .then(|| handle.take(&ledger))
            .flatten();

        (begun, pending)
    };
    let (Begin::Fresh(id), Err(error)) = (&begun, handle.write(pending)) else {
        return Ok(begun);
    };
    // a key that cannot be recorded would run again after a restart: answer it failed instead of running it
    tracing::warn!(%error, "the action ledger could not be kept; the action is not run");
    let refused = Response {
        id: id.clone(),
        status: Status::Failed,
        output: String::new(),
        error: "the action ledger could not be written; nothing was run".to_owned(),
    };
    handle
        .ledger
        .lock()
        .map_err(|_poisoned| ())?
        .finish(key, refused.clone());

    Ok(Begin::Seen(Outcome::Done(refused)))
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
    if let Err(error) = check_scene(handle, &request) {
        return (Reply::json(400, &json!({ "error": error })), None);
    }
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
    let pending = handle.ledger.lock().ok().and_then(|mut ledger| {
        ledger.finish(&request.idempotency_key, response.clone());
        handle.take(&ledger)
    });
    if let Err(error) = handle.write(pending) {
        tracing::warn!(%error, "the action ledger could not be kept; a restart may run this key again");
    }
    (response_reply(&response), Some(format!("action:{id}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use serde_json::{Value, json};
    use std::os::unix::fs::PermissionsExt as _;
    use std::sync::atomic::AtomicUsize;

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
    fn two_clients_with_one_key_cause_one_effect() {
        let (handle, runs, seen) = counting();
        let (first, key) = answer(&handle, &body("gui", "k1", 2));
        let (second, again) = answer(&handle, &body("tui", "k1", 2));

        assert_eq!(runs.load(Ordering::SeqCst), 1);
        assert_eq!(seen.lock().unwrap().clone(), vec![vec!["icebox", "w1"]]);
        assert_eq!(parsed(&first), parsed(&second));
        assert_eq!(parsed(&first)["status"], "ok");
        assert_eq!(key, Some("action:act-1".to_owned()));
        assert_eq!(again, None);
    }

    #[test]
    fn a_restarted_daemon_never_runs_a_finished_key_again() -> Result<(), Box<dyn std::error::Error>>
    {
        let dir = tempfile::tempdir()?;
        let file = dir.path().join(ob_action::LEDGER_FILE);
        let (before, runs, _seen) = counting();
        let before = before.with_ledger_file(file.clone());
        let (first, _key) = answer(&before, &body("gui", "k1", 2));

        let (after, reruns, _seen) = counting();
        let after = after.with_ledger_file(file.clone());
        let (second, again) = answer(&after, &body("tui", "k1", 2));

        assert_eq!(
            (runs.load(Ordering::SeqCst), reruns.load(Ordering::SeqCst)),
            (1, 0)
        );
        assert_eq!(parsed(&first), parsed(&second));
        assert_eq!(again, None);
        let (fresh, _key) = answer(&after, &body("tui", "k2", 2));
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

        drop(answer(&handle, &body("gui", "k1", 2)));

        assert_eq!(runs.load(Ordering::SeqCst), 1);
        assert_eq!(
            std::fs::read_to_string(dir.path().join("action-ledger.json.bad"))?,
            "{not json"
        );

        Ok(())
    }

    #[test]
    fn a_key_that_cannot_be_recorded_is_not_run() -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let blocker = dir.path().join("file");
        std::fs::write(&blocker, "")?;
        let (handle, runs, _seen) = counting();
        let handle = handle.with_ledger_file(blocker.join(ob_action::LEDGER_FILE));

        let (reply, _key) = answer(&handle, &body("gui", "k1", 2));
        let (again, _key) = answer(&handle, &body("gui", "k1", 2));

        assert_eq!(runs.load(Ordering::SeqCst), 0);
        assert_eq!(parsed(&reply)["status"], "failed");
        assert_eq!(parsed(&reply), parsed(&again));

        Ok(())
    }

    /// A root with the folders of workspaces w1 and w2.
    fn world() -> Result<tempfile::TempDir, Box<dyn std::error::Error>> {
        let root = tempfile::tempdir()?;
        std::fs::create_dir_all(root.path().join("w1/app"))?;
        std::fs::create_dir_all(root.path().join("w2"))?;

        Ok(root)
    }

    fn scene_body(cwd: &str, env: &Value) -> Vec<u8> {
        let mut sent: Value = serde_json::from_slice(&body("gui", "k1", 2)).unwrap();
        sent["cwd"] = json!(cwd);
        sent["env"] = env.clone();

        sent.to_string().into_bytes()
    }

    #[test]
    fn the_command_runs_where_and_as_the_caller_stands() -> Result<(), Box<dyn std::error::Error>> {
        let root = world()?;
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
        let handle = ActionHandle::new(runner).with_root(root.path().to_path_buf());
        let cwd = root.path().join("w1/app").to_string_lossy().into_owned();

        let (reply, _key) = answer(
            &handle,
            &scene_body(&cwd, &json!({ "OVERBRIDGE_NAME": "w1" })),
        );

        assert_eq!(reply.status, 200);
        assert_eq!(
            stood.lock().unwrap().clone(),
            Some(Scene {
                cwd: Some(PathBuf::from(cwd)),
                env: vec![("OVERBRIDGE_NAME".to_owned(), "w1".to_owned())],
            })
        );

        Ok(())
    }

    #[test]
    fn a_caller_cannot_act_as_a_workspace_it_does_not_stand_in()
    -> Result<(), Box<dyn std::error::Error>> {
        let root = world()?;
        let path = |rel: &str| root.path().join(rel).to_string_lossy().into_owned();
        let cases = [
            (path("w2"), json!({ "OVERBRIDGE_NAME": "w1" })),
            (path("w1"), json!({ "OVERBRIDGE_NAME": "w2" })),
            (path("w1"), json!({ "OVERBRIDGE_TAB": "orchestrator" })),
            (
                path("w1"),
                json!({ "OVERBRIDGE_NAME": "w1", "OVERBRIDGE_TAB": "orchestrator" }),
            ),
            (path("gone"), json!({})),
        ];

        for (cwd, env) in cases {
            let (counted, runs, _seen) = counting();
            let handle = counted.with_root(root.path().to_path_buf());

            let (reply, key) = answer(&handle, &scene_body(&cwd, &env));

            assert_eq!(
                (reply.status, runs.load(Ordering::SeqCst), key),
                (400, 0, None),
                "{cwd} {env}"
            );
        }

        let (counted, _runs, _seen) = counting();
        let (unvouched, _key) = answer(
            &counted,
            &scene_body(&path("w1"), &json!({ "OVERBRIDGE_NAME": "w1" })),
        );
        assert_eq!(unvouched.status, 400);

        Ok(())
    }

    #[test]
    fn a_new_key_runs_again() {
        let (handle, runs, _seen) = counting();
        drop(answer(&handle, &body("gui", "k1", 2)));
        drop(answer(&handle, &body("gui", "k2", 2)));
        assert_eq!(runs.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn a_schema_mismatch_is_refused_and_runs_nothing() {
        let (handle, runs, _seen) = counting();
        let (reply, key) = answer(&handle, &body("gui", "k1", 9));
        assert_eq!(reply.status, 409);
        assert_eq!(
            parsed(&reply)["error"],
            "action schema version mismatch: server 2, client 9"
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
        let (first, _key) = answer(&handle, &body("gui", "k1", 2));
        let (second, _again) = answer(&handle, &body("tui", "k1", 2));
        assert_eq!(parsed(&first)["status"], "failed");
        assert_eq!(parsed(&first), parsed(&second));
        assert_eq!(parsed(&first)["error"], "no such workspace");
    }

    #[test]
    fn a_runner_that_panics_is_answered_failed_and_remembered() {
        let runner: Runner = Arc::new(|_words, _scene| panic!("boom"));
        let handle = ActionHandle::new(runner);
        let (first, _key) = answer(&handle, &body("gui", "k1", 2));
        let (second, _again) = answer(&handle, &body("tui", "k1", 2));
        assert_eq!(parsed(&first)["status"], "failed");
        assert_eq!(parsed(&first), parsed(&second));
    }

    fn human_body(token: Option<&str>) -> Vec<u8> {
        serde_json::to_vec(&json!({
            "version": 2,
            "action": "request-deny",
            "args": { "id": "ab12", "digest": "d1" },
            "idempotencyKey": "k9",
            "clientId": "gui",
            "humanToken": token,
        }))
        .unwrap()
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
}
