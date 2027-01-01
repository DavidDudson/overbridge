//! `overbridge status [--all] [--json]`, from the state file and git.
//!
//! An unknown flag is worded as Node's `parseArgs` words it, a state file or record of an odd shape
//! as `state.json: <what is wrong>`. A workspace name outside ASCII letters, digits and `-_.` sorts by byte weight.

use std::collections::HashMap;
use std::panic::AssertUnwindSafe;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, PoisonError};

use serde_json::{Map, Value};

use crate::env::Env;
use crate::git::Git;
use crate::natural;
use crate::stack::{Stack, containing};
use crate::status_facts::{self, Facts};
use crate::table;

/// The flags `status` takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Flags {
    pub all: bool,
    pub json: bool,
}

/// Why `status` printed nothing.
#[derive(Debug, thiserror::Error)]
pub(crate) enum StatusError {
    #[error(
        "Unknown option '{0}'. To specify a positional argument starting with a '-', place it at the end of the command after '--', as in '-- \"{0}\""
    )]
    Unknown(String),
    #[error("Option '{0}' does not take an argument")]
    TakesNone(&'static str),
    /// The state file or one of its records is not what `overbridge` writes.
    #[error("state.json: {0}")]
    State(String),
    #[error("no workspace '{0}'")]
    NoWorkspace(String),
    #[error("cannot read the worktree {}", .0.display())]
    Worktree(PathBuf),
    #[error(transparent)]
    Stacks(#[from] ob_stacks::StackError),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
}

/// `status`'s arguments after the command word, parsed as `parseArgs` does with positionals allowed (and ignored).
///
/// # Errors
/// The message for an option `status` does not take, or one given a value.
pub(crate) fn parse_flags(args: &[&str]) -> Result<Flags, StatusError> {
    let mut flags = Flags {
        all: false,
        json: false,
    };

    for arg in args.iter().take_while(|arg| **arg != "--") {
        if let Some(long) = arg.strip_prefix("--") {
            long_option(&mut flags, long)?;
        } else if let Some(shorts) = arg.strip_prefix('-') {
            short_options(&mut flags, shorts)?;
        }
    }

    Ok(flags)
}

/// A `--name` or `--name=value` option.
fn long_option(flags: &mut Flags, long: &str) -> Result<(), StatusError> {
    let (name, value) = long
        .split_once('=')
        .map_or((long, None), |(name, value)| (name, Some(value)));

    match (name, value) {
        ("all", None) => flags.all = true,
        ("json", None) => flags.json = true,
        ("all", Some(_)) => return Err(StatusError::TakesNone("-a, --all")),
        ("json", Some(_)) => return Err(StatusError::TakesNone("--json")),
        _ => return Err(StatusError::Unknown(format!("--{name}"))),
    }

    Ok(())
}

/// The letters of a `-a` or `-ab` option (a bare `-` is a positional).
fn short_options(flags: &mut Flags, shorts: &str) -> Result<(), StatusError> {
    let cluster = shorts.chars().count() > 1;

    for short in shorts.chars() {
        match short {
            'a' => flags.all = true,
            other if cluster => return Err(StatusError::Unknown(other.to_string())),
            other => return Err(StatusError::Unknown(format!("-{other}"))),
        }
    }

    Ok(())
}

/// The text `status` prints.
///
/// # Errors
/// The state file cannot be read, or holds a record of an odd shape, or names no workspace `env` is bound to.
pub(crate) fn render(env: &Env, git: &dyn Git, flags: Flags) -> Result<String, StatusError> {
    let rows = rows(env, git, flags)?;

    if flags.json {
        let rows: Vec<Value> = rows
            .into_iter()
            .map(|row| Value::Object(row.json))
            .collect();

        return Ok(format!(
            "{}\n",
            serde_json::to_string_pretty(&Value::Array(rows))?
        ));
    }
    let cells: Vec<Vec<String>> = rows
        .iter()
        .map(|row| row.cells(env.name.as_deref()))
        .collect();

    Ok(table::render(
        &["ws", "repo", "claim", "pr", "head", "stack", ""],
        &cells,
    ))
}

/// One printed row: the JSON object and what the table needs beside it.
struct Row {
    json: Map<String, Value>,
    stack: Option<Stack>,
}

impl Row {
    fn text(&self, key: &str) -> &str {
        self.json
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
    }

    fn flag(&self, key: &str) -> bool {
        self.json.get(key).and_then(Value::as_bool).unwrap_or(false)
    }

    fn cells(&self, cur: Option<&str>) -> Vec<String> {
        let (ws, repo, branch, head) = (
            self.text("ws"),
            self.text("repo"),
            self.text("branch"),
            self.text("head"),
        );
        let pr = self
            .json
            .get("pr")
            .and_then(Value::as_u64)
            .map_or_else(String::new, |count| format!("#{count}"));
        let agent = self.text("agent");
        let from = self.json.get("reboundFrom").map(|row| {
            let pr = row
                .get("pr")
                .and_then(Value::as_u64)
                .map_or_else(String::new, |count| format!(" #{count}"));

            format!(
                "from {}{pr}",
                row.get("branch")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
            )
        });
        let proposals = self
            .json
            .get("proposals")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let notes = [
            (agent != "claude").then(|| agent.to_owned()),
            self.flag("removing").then(|| "removing".to_owned()),
            self.flag("lsp").then(|| "lsp".to_owned()),
            Some(held_note(
                self.text("standing"),
                match self.text("reason") {
                    "" if !self.text("login").is_empty() => "login expired",
                    reason => reason,
                },
                self.text("stranded"),
            )),
            self.json
                .get("cleanup")
                .and_then(Value::as_str)
                .map(|text| format!("ready for cleanup: {text}")),
            self.json
                .get("markedForRemoval")
                .and_then(Value::as_str)
                .map(|cause| format!("marked for removal: {cause}")),
            (proposals > 0).then(|| {
                format!(
                    "{proposals} proposal{} waiting",
                    if proposals == 1 { "" } else { "s" }
                )
            }),
            self.json.get("waits").map(status_facts::waits_line),
            self.flag("dirty").then(|| "dirty".to_owned()),
            from,
        ];

        vec![
            if cur == Some(ws) {
                format!("{ws}*")
            } else {
                ws.to_owned()
            },
            repo.to_owned(),
            if branch.is_empty() && !repo.is_empty() {
                "-".to_owned()
            } else {
                branch.to_owned()
            },
            pr,
            if head == branch {
                String::new()
            } else {
                head.to_owned()
            },
            self.stack
                .as_ref()
                .map_or_else(String::new, |string| stack_cell(string, head)),
            notes
                .into_iter()
                .flatten()
                .filter(|count| !count.is_empty())
                .collect::<Vec<_>>()
                .join(" "),
        ]
    }
}

/// `#724 1/3 (#724 #725 -)`: the stack's PR (or `local`), the layer HEAD is on, and each layer's PR.
fn stack_cell(string: &Stack, head: &str) -> String {
    let at = string
        .layers
        .iter()
        .position(|line| line.branch == head)
        .map_or_else(
            || "-".to_owned(),
            |index| index.saturating_add(1).to_string(),
        );
    let prs: Vec<String> = string
        .layers
        .iter()
        .map(|line| {
            line.pr
                .map_or_else(|| "-".to_owned(), |count| format!("#{count}"))
        })
        .collect();
    let id = string
        .number
        .map_or_else(|| "local".to_owned(), |count| format!("#{count}"));

    format!("{id} {at}/{} ({})", string.layers.len(), prs.join(" "))
}

fn rows(env: &Env, git: &dyn Git, flags: Flags) -> Result<Vec<Row>, StatusError> {
    let state = read_state(&env.meta())?;
    let workspaces = state
        .get("workspaces")
        .and_then(Value::as_object)
        .ok_or_else(|| odd("workspaces is not a mapping"))?;
    let mut names: Vec<&str> = match env.name.as_deref() {
        Some(bound) if !flags.all => {
            let (name, _) = workspaces
                .get_key_value(bound)
                .ok_or_else(|| StatusError::NoWorkspace(bound.to_owned()))?;

            vec![name.as_str()]
        }
        _ => workspaces.keys().map(String::as_str).collect(),
    };

    names.sort_by(|arg, byte| natural::compare(arg, byte));
    let reads = read_worktrees(git, &worktrees(env, &names, workspaces));
    let mut stacks: HashMap<String, Vec<Stack>> = HashMap::new();
    let mut out = Vec::new();

    for ws in names {
        let work = workspaces
            .get(ws)
            .and_then(Value::as_object)
            .ok_or_else(|| odd(&format!("workspace '{ws}' is not a mapping")))?;

        out.extend(workspace_rows(env, &reads, ws, work, &mut stacks)?);
    }

    Ok(out)
}

/// The failure for a state file or record of an odd shape.
fn odd(what: &str) -> StatusError {
    StatusError::State(what.to_owned())
}

/// HEAD and the changed files of each worktree.
type Reads = HashMap<PathBuf, (String, Vec<String>)>;

/// The worktree of every repo claim of `names`, in order; a record of an odd shape adds none (the row pass fails it).
fn worktrees(env: &Env, names: &[&str], workspaces: &Map<String, Value>) -> Vec<PathBuf> {
    names
        .iter()
        .filter_map(|ws| {
            let repos = workspaces.get(*ws)?.get("repos")?.as_object()?;

            Some(repos.keys().map(move |repo| env.root.join(ws).join(repo)))
        })
        .flatten()
        .collect()
}

/// Most worktrees read at once: each `git status` is a process of its own.
const READERS: usize = 8;

/// `head` and `changed` of every worktree, on up to [`READERS`] threads, so the wall time is the slowest worktrees' and not the sum.
fn read_worktrees(git: &dyn Git, paths: &[PathBuf]) -> Reads {
    let next = AtomicUsize::new(0);
    let reads = Mutex::new(Reads::new());
    let worker = || {
        loop {
            let index = next.fetch_add(1, Ordering::Relaxed);
            let Some(wt) = paths.get(index) else { break };

            // a read that panics leaves its worktree out, and the row pass then fails `status`
            if let Ok(read) =
                std::panic::catch_unwind(AssertUnwindSafe(|| (git.head(wt), git.changed(wt))))
            {
                reads
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .insert(wt.clone(), read);
            }
        }
    };

    if paths.len() < 2 {
        worker();
    } else {
        std::thread::scope(|string| {
            for _ in 0..paths.len().min(READERS) {
                string.spawn(worker);
            }
        });
    }

    reads.into_inner().unwrap_or_else(PoisonError::into_inner)
}

fn read_state(meta: &Path) -> Result<Value, StatusError> {
    match std::fs::read_to_string(meta.join("state.json")) {
        Ok(text) => serde_json::from_str::<Value>(&text)
            .map_err(|err| odd(&format!("invalid JSON ({err})")))
            .and_then(|state| {
                if state.is_object() {
                    Ok(state)
                } else {
                    Err(odd("expected a mapping"))
                }
            }),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            Ok(serde_json::json!({"version": 1, "workspaces": {}}))
        }
        Err(err) => Err(odd(&err.to_string())),
    }
}

/// What every row of one workspace shares.
struct Header<'a> {
    ws: &'a str,
    agent: &'a str,
    iceboxed: bool,
    reason: Option<String>,
    standing: Option<&'static str>,
    stranded: Option<String>,
    logged_out: bool,
    facts: Facts,
}

/// Where a row's worktree stands.
struct Place<'a> {
    repo: &'a str,
    branch: &'a str,
    head: &'a str,
}

impl Header<'_> {
    fn build(&self, place: &Place<'_>, dirty: bool, pr: Option<Value>) -> Map<String, Value> {
        let mut job = Map::new();
        job.insert("ws".to_owned(), self.ws.into());
        job.insert("agent".to_owned(), self.agent.into());
        job.insert("repo".to_owned(), place.repo.into());
        job.insert("branch".to_owned(), place.branch.into());
        if let Some(pr) = pr {
            job.insert("pr".to_owned(), pr);
        }
        job.insert("head".to_owned(), place.head.into());
        job.insert("dirty".to_owned(), dirty.into());
        job.insert("iceboxed".to_owned(), self.iceboxed.into());
        if let Some(row) = &self.reason {
            job.insert("reason".to_owned(), row.as_str().into());
        }
        if let Some(standing) = self.standing {
            job.insert("standing".to_owned(), standing.into());
        }
        if self.logged_out {
            job.insert("login".to_owned(), "expired".into());
        }
        if let Some(why) = &self.stranded {
            job.insert("stranded".to_owned(), why.as_str().into());
        }

        job
    }
}

/// What a row of one repo claim reads from: the environment, the git reads and the shared header.
struct Scope<'a> {
    env: &'a Env,
    reads: &'a Reads,
    header: Header<'a>,
}

/// A member of the wrong shape.
struct Malformed;

/// A member that may be absent or null, otherwise a value of the shape `read` accepts.
fn member<'a, T>(
    owner: &'a Map<String, Value>,
    key: &str,
    read: impl FnOnce(&'a Value) -> Option<T>,
) -> Result<Option<T>, Malformed> {
    match owner.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(value) => read(value).map(Some).ok_or(Malformed),
    }
}

/// The rows of one workspace: one per repo claim, or one bare row when it holds none.
fn workspace_rows(
    env: &Env,
    reads: &Reads,
    ws: &str,
    work: &Map<String, Value>,
    stacks: &mut HashMap<String, Vec<Stack>>,
) -> Result<Vec<Row>, StatusError> {
    let shape = |key: &str| odd(&format!("workspace '{ws}' has a {key} of the wrong type"));
    let agent = member(work, "agent", Value::as_str)
        .map_err(|Malformed| shape("agent"))?
        .unwrap_or("claude");
    let (iceboxed, reason) = icebox(work.get("iceboxed")).ok_or_else(|| shape("iceboxed"))?;
    let meta = env.root.join(".overbridge");
    let logged_out = ob_fs::login::waiting(&meta).iter().any(|name| name == ws);
    let header = Header {
        ws,
        agent,
        iceboxed,
        reason,
        standing: status_facts::standing(&meta, ws, work, logged_out),
        logged_out,
        stranded: work
            .get("stranded")
            .and_then(|mark| mark.get("why"))
            .and_then(Value::as_str)
            .map(str::to_owned),
        facts: status_facts::of(&env.root, ws, work),
    };
    let repos = member(work, "repos", |row| row.as_object().cloned())
        .map_err(|Malformed| shape("repos"))?
        .unwrap_or_default();

    if repos.is_empty() {
        let place = Place {
            repo: "",
            branch: "",
            head: "",
        };
        let mut job = header.build(&place, false, None);
        tail(&mut job, &header.facts, None, None);
        finish(&mut job, &header.facts, &[]);

        return Ok(vec![Row {
            json: job,
            stack: None,
        }]);
    }
    let scope = Scope { env, reads, header };
    let mut rows = Vec::new();

    for (repo, claim) in &repos {
        rows.push(claim_row(&scope, stacks, repo, claim)?);
    }

    Ok(rows)
}

/// The row of one repo claim of the workspace.
fn claim_row(
    scope: &Scope<'_>,
    stacks: &mut HashMap<String, Vec<Stack>>,
    repo: &str,
    claim: &Value,
) -> Result<Row, StatusError> {
    let ws = scope.header.ws;
    let shape = |key: &str| odd(&format!("claim {ws}/{repo} has a {key} of the wrong type"));
    let claim = claim
        .as_object()
        .ok_or_else(|| odd(&format!("claim {ws}/{repo} is not a mapping")))?;
    let branch = member(claim, "branch", Value::as_str)
        .map_err(|Malformed| shape("branch"))?
        .unwrap_or("");
    let pr = member(claim, "pr", |count| count.as_u64().map(Value::from))
        .map_err(|Malformed| shape("pr"))?;
    let rebound = member(claim, "reboundFrom", |row| {
        row.as_object().map(|_| row.clone())
    })
    .map_err(|Malformed| shape("reboundFrom"))?;

    if !stacks.contains_key(repo) {
        stacks.insert(
            repo.to_owned(),
            ob_stacks::display_stacks(&scope.env.root, repo)?,
        );
    }
    let known = stacks.get(repo).ok_or_else(|| odd("stacks"))?;
    let wt = scope.env.root.join(ws).join(repo);
    let (head, changed) = scope
        .reads
        .get(&wt)
        .ok_or_else(|| StatusError::Worktree(wt.clone()))?;
    let found = containing(known, head)
        .or_else(|| containing(known, branch))
        .cloned();
    let place = Place { repo, branch, head };
    let mut job = scope.header.build(&place, !changed.is_empty(), pr);
    tail(&mut job, &scope.header.facts, found.as_ref(), rebound);
    finish(&mut job, &scope.header.facts, changed);

    Ok(Row {
        json: job,
        stack: found,
    })
}

/// How a workspace is held (its standing), then why.
fn held_note(standing: &str, reason: &str, stranded: &str) -> String {
    let why = [reason, stranded]
        .into_iter()
        .filter(|why| !why.is_empty() && *why != standing && *why != "frozen")
        .collect::<Vec<_>>()
        .join(", ");

    match (standing, why.as_str()) {
        ("", _) => reason.to_owned(),
        (_, "") => standing.to_owned(),
        _ => format!("{standing}: {why}"),
    }
}

/// Whether the workspace is iceboxed and the label shown for it; None when the record is not a mapping.
fn icebox(record: Option<&Value>) -> Option<(bool, Option<String>)> {
    let Some(record) = record.filter(|row| !row.is_null()) else {
        return Some((false, None));
    };

    Some((true, Some(status_facts::icebox_label(record.as_object()?))))
}

/// The keys after `reason`: the stack, where it was rebound from, the cleanup line, then `removing` and `proposals`.
fn tail(
    job: &mut Map<String, Value>,
    facts: &Facts,
    stack: Option<&Stack>,
    rebound: Option<Value>,
) {
    if let Some(string) = stack {
        job.insert("stack".to_owned(), string.to_json());
    }
    if let Some(row) = rebound {
        job.insert("reboundFrom".to_owned(), row);
    }
    if let Some(line) = &facts.cleanup {
        job.insert("cleanup".to_owned(), line.as_str().into());
    }
    if let Some(cause) = &facts.marked {
        job.insert("markedForRemoval".to_owned(), cause.as_str().into());
    }
    if let Some(waits) = &facts.waits {
        job.insert("waits".to_owned(), waits.clone());
    }
    job.insert("removing".to_owned(), facts.removing.into());
    job.insert("proposals".to_owned(), facts.proposals.into());
}

/// The keys last: the changed files of a dirty worktree, then `lsp`.
fn finish(job: &mut Map<String, Value>, facts: &Facts, changed: &[String]) {
    if !changed.is_empty() {
        job.insert(
            "changed".to_owned(),
            Value::Array(changed.iter().cloned().map(Value::from).collect()),
        );
    }
    if facts.lsp {
        job.insert("lsp".to_owned(), true.into());
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    /// Answers from the worktree's own path, so a row holding another worktree's answer shows.
    struct ByPath;

    impl Git for ByPath {
        fn head(&self, wt: &Path) -> String {
            format!("head-of-{}", ws_of(wt))
        }

        fn changed(&self, wt: &Path) -> Vec<String> {
            if ws_of(wt).ends_with(['1', '3', '5', '7', '9']) {
                vec![format!("?? {}", ws_of(wt))]
            } else {
                Vec::new()
            }
        }

        fn toplevel(&self, _cwd: &Path) -> Option<PathBuf> {
            None
        }
    }

    fn ws_of(wt: &Path) -> String {
        wt.parent()
            .and_then(Path::file_name)
            .map_or_default(|count| count.to_string_lossy().into_owned())
    }

    #[test]
    fn many_worktrees_read_on_threads_keep_their_own_answers_in_order() {
        let dir = tempfile::tempdir().unwrap();
        let meta = dir.path().join(".overbridge");
        std::fs::create_dir_all(&meta).unwrap();
        std::fs::create_dir_all(dir.path().join(".bare/app.git")).unwrap();
        let workspaces: Map<String, Value> = (1..=12)
            .map(|index| {
                (
                    format!("w{index}"),
                    serde_json::json!({"repos": {"app": {"branch": "b"}}}),
                )
            })
            .collect();
        std::fs::write(
            meta.join("state.json"),
            serde_json::json!({"version": 1, "workspaces": workspaces}).to_string(),
        )
        .unwrap();
        let env = Env {
            cwd: dir.path().to_owned(),
            root: dir.path().to_owned(),
            name: None,
            vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
        };
        let flags = Flags {
            all: true,
            json: true,
        };

        let json: Value = serde_json::from_str(&render(&env, &ByPath, flags).unwrap()).unwrap();
        let got: Vec<(&str, &str, bool)> = json
            .as_array()
            .unwrap()
            .iter()
            .map(|row| {
                (
                    row["ws"].as_str().unwrap(),
                    row["head"].as_str().unwrap(),
                    row["dirty"].as_bool().unwrap(),
                )
            })
            .collect();

        assert_eq!(
            got,
            vec![
                ("w1", "head-of-w1", true),
                ("w2", "head-of-w2", false),
                ("w3", "head-of-w3", true),
                ("w4", "head-of-w4", false),
                ("w5", "head-of-w5", true),
                ("w6", "head-of-w6", false),
                ("w7", "head-of-w7", true),
                ("w8", "head-of-w8", false),
                ("w9", "head-of-w9", true),
                ("w10", "head-of-w10", false),
                ("w11", "head-of-w11", true),
                ("w12", "head-of-w12", false),
            ]
        );
    }
}
