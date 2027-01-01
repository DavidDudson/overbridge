//! `overbridge propose`: how an agent submits rules, docs, markdown and comment changes for the user to approve. JSON
//! out; exit 1 on a refusal.

use std::path::{Component, Path, PathBuf};

use ob_comments::prose_kind;
use ob_config::Approvals;
use ob_fs::is_read_only;
use ob_recommend::{PatchError as CommentError, comment_patches};
use serde::Serialize;
use serde_json::json;

use crate::apply::ApplyMode;
use crate::classify::{Kind, classify, code_refusal, parse_patch};
use crate::model::{
    Batch, ModelError, NewProposal, NewReply, Status, add, add_reply, result_of, revise,
};
use crate::review::{Clock, review};
use crate::store::{UpdateError, lock_decisions, read_batch, update_batch};
use ob_state::StepRecord;

pub const ROUTES: &[&[&str]] = &[
    &["propose", "add"],
    &["propose", "add-comments"],
    &["propose", "reply"],
    &["propose", "update"],
    &["propose", "status"],
    &["propose", "clear"],
    &["propose", "withdraw"],
    &["propose", "review"],
    &["propose", "open"],
];

const USAGE: &str = "usage: overbridge propose add --why <reason> (--diff <unified diff> | --patch <file>) [--applied] [--dir <folder>]\n       overbridge propose add-comments <proposals.json>\n       overbridge propose reply <thread-id|owner/repo#n|JIRA-KEY> --body <text> --why <reason>\n       overbridge propose update <id> (--diff <unified diff> | --patch <file>) [--why <reason>]\n       overbridge propose status | review [--timeout-seconds n] | open | clear\n       overbridge propose withdraw <id>";

#[derive(Debug, PartialEq, Eq)]
pub struct Reply {
    pub code: i32,
    pub stdout: String,
    pub stderr: String,
}

impl Reply {
    fn json(code: i32, value: &impl Serialize) -> Self {
        let line = serde_json::to_string(value).unwrap_or_default();

        Self {
            code,
            stdout: format!("{line}\n"),
            stderr: String::new(),
        }
    }

    fn thrown(message: &str) -> Self {
        Self {
            code: 1,
            stdout: String::new(),
            stderr: format!("overbridge: {message}\n"),
        }
    }

    fn refused(error: &str) -> Self {
        Self::json(1, &json!({"ok": false, "error": error}))
    }
}

impl std::fmt::Debug for Env<'_> {
    fn fmt(&self, file: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        file.debug_struct("Env")
            .field("ws", &self.ws)
            .field("cwd", &self.cwd)
            .finish_non_exhaustive()
    }
}

pub struct Env<'env> {
    pub meta: &'env Path,
    pub ws: &'env str,
    pub cwd: &'env Path,
    /// Inside it only rules, docs, markdown and comments are proposals.
    pub ws_dir: Option<&'env Path>,
    pub repo_root: &'env dyn Fn(&Path) -> Option<PathBuf>,
    pub apply: &'env dyn Fn(&Path, &str, ApplyMode) -> Option<String>,
    pub read_file: &'env dyn Fn(&Path) -> Option<String>,
    pub clock: &'env Clock<'env>,
}

/// Lexical: no symlinks.
fn resolve(base: &Path, target: &str) -> PathBuf {
    let joined = if Path::new(target).is_absolute() {
        PathBuf::from(target)
    } else {
        base.join(target)
    };
    let mut out = PathBuf::new();

    for part in joined.components() {
        match part {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            Component::Prefix(_) | Component::RootDir | Component::Normal(_) => {
                out.push(part.as_os_str());
            }
        }
    }

    out
}

fn inside(dir: &Path, parent: &Path) -> bool {
    dir == parent || dir.starts_with(parent)
}

#[derive(Debug, thiserror::Error)]
#[error("{0}")]
struct Refusal(String);

impl Refusal {
    fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }
}

struct Checked {
    dir: PathBuf,
    file: String,
    kind: Kind,
}

/// `applied` says the diff is already in the tree.
fn check(
    env: &Env<'_>,
    diff: &str,
    applied: bool,
    target: Option<&str>,
) -> Result<Checked, Refusal> {
    let parsed = parse_patch(diff).map_err(|error| Refusal::new(error.to_string()))?;
    let file = parsed.file;
    let base = target.map_or_else(|| env.cwd.to_path_buf(), |given| resolve(env.cwd, given));
    let dir = (env.repo_root)(&base).unwrap_or(base);
    let kinded = classify(&file, diff);
    let in_workspace = env.ws_dir.is_some_and(|ws_dir| inside(&dir, ws_dir));

    if kinded == Kind::Code && in_workspace {
        return Err(Refusal::new(code_refusal(&file)));
    }

    let kind = if kinded == Kind::Code {
        Kind::Other
    } else {
        kinded
    };
    let gated = match kind {
        Kind::Rules | Kind::Docs | Kind::Markdown => prose_kind(&file),
        Kind::Comments => Some("comments"),
        Kind::Code | Kind::Other | Kind::Reply => None,
    };

    if let Some(name) = gated.filter(|_| in_workspace)
        && Approvals::read_marker(env.meta, env.ws).is_some_and(|set| !set.needs(name))
    {
        return Err(Refusal::new(format!(
            "{file}: {name} changes need no approval in this workspace (agent.approvals). Make the edit directly."
        )));
    }

    if is_read_only(&dir.join(&file)) {
        return Err(Refusal::new(format!(
            "{file}: is read-only, so a change to it is never proposed. Ask the user to make it in the source that generates the file."
        )));
    }

    let mode = if applied {
        ApplyMode::CheckRevert
    } else {
        ApplyMode::CheckApply
    };

    if let Some(problem) = (env.apply)(&dir, diff, mode) {
        let what = if applied {
            "the diff is not in the tree as given"
        } else {
            "the diff does not apply"
        };

        return Err(Refusal::new(format!(
            "{file}: {what} ({problem}). Read the file again and diff against its current content."
        )));
    }

    Ok(Checked { dir, file, kind })
}

#[derive(Default)]
struct Parsed {
    values: Vec<(String, String)>,
    flags: Vec<String>,
    positionals: Vec<String>,
}

impl Parsed {
    fn value(&self, name: &str) -> Option<&str> {
        self.values
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, found)| found.as_str())
    }

    fn flag(&self, name: &str) -> bool {
        self.flags.iter().any(|key| key == name)
    }
}

/// Their value may start with dashes: a unified diff begins `---`.
const VALUE_FLAGS: [&str; 4] = ["--why", "--patch", "--diff", "--body"];

/// `strings` are flags that take a value.
fn parse(
    args: &[String],
    strings: &[&str],
    booleans: &[&str],
    positionals: bool,
) -> Result<Parsed, Refusal> {
    let mut parsed = Parsed::default();
    let mut rest = args.iter();

    while let Some(arg) = rest.next() {
        let (name, inline) = arg
            .split_once('=')
            .map_or((arg.as_str(), None), |(head, tail)| (head, Some(tail)));

        if strings.contains(&name) && arg.starts_with("--") {
            let value = match inline {
                Some(text) => text.to_owned(),
                None => match rest.next() {
                    Some(next) if VALUE_FLAGS.contains(&name) || !next.starts_with('-') => {
                        next.clone()
                    }
                    _ => {
                        return Err(Refusal::new(format!(
                            "Option '{name} <value>' argument missing"
                        )));
                    }
                },
            };

            parsed.values.push((name.to_owned(), value));
        } else if booleans.contains(&name) && inline.is_none() {
            parsed.flags.push(name.to_owned());
        } else if arg.starts_with('-') && arg.len() > 1 {
            return Err(Refusal::new(format!(
                "Unknown option '{name}'. To specify a positional argument starting with a '-', place it at the end of the command after '--', e.g. 'ob propose -- \"{arg}\"'"
            )));
        } else if positionals {
            parsed.positionals.push(arg.clone());
        } else {
            return Err(Refusal::new(format!(
                "Unexpected argument '{arg}'. This command does not take positional arguments"
            )));
        }
    }

    Ok(parsed)
}

fn diff_of(env: &Env<'_>, parsed: &Parsed) -> Result<String, Reply> {
    let (diff, patch) = (parsed.value("--diff"), parsed.value("--patch"));

    if diff.is_some() == patch.is_some() {
        return Err(Reply::thrown(&format!(
            "give exactly one of --diff or --patch\n{USAGE}"
        )));
    }

    if let Some(text) = diff {
        return Ok(text.to_owned());
    }

    let name = patch.unwrap_or_default();

    (env.read_file)(&resolve(env.cwd, name))
        .ok_or_else(|| Reply::thrown(&format!("{name}: cannot read the patch file")))
}

fn pending(batch: &Batch) -> usize {
    batch
        .proposals
        .iter()
        .filter(|proposal| proposal.status == Status::Pending)
        .count()
}

fn add_one(env: &Env<'_>, args: &[String]) -> Reply {
    let parsed = match parse(
        args,
        &["--why", "--diff", "--patch", "--dir"],
        &["--applied"],
        false,
    ) {
        Ok(parsed) => parsed,
        Err(refusal) => return Reply::thrown(&refusal.to_string()),
    };
    let why = parsed.value("--why").map_or("", str::trim);

    if why.is_empty() {
        return Reply::thrown(&format!(
            "--why is required. The user sees it beside the diff.\n{USAGE}"
        ));
    }

    let diff = match diff_of(env, &parsed) {
        Ok(diff) => diff,
        Err(reply) => return reply,
    };
    let applied = parsed.flag("--applied");
    let checked = match check(env, &diff, applied, parsed.value("--dir")) {
        Ok(checked) => checked,
        Err(refusal) => return Reply::refused(&refusal.to_string()),
    };
    let item = NewProposal {
        dir: checked.dir.to_string_lossy().into_owned(),
        file: checked.file,
        kind: checked.kind,
        why: why.to_owned(),
        diff,
        applied,
    };
    let stored = update_batch::<String>(env.meta, env.ws, |batch| Ok(add(&batch, vec![item]).0));

    match stored {
        Ok(next) => Reply::json(
            0,
            &json!({"ok": true, "id": next.next_id.saturating_sub(1), "kind": checked.kind, "pending": pending(&next)}),
        ),
        Err(error) => Reply::thrown(&error.to_string()),
    }
}

fn add_comments(env: &Env<'_>, args: &[String]) -> Reply {
    let [file] = args else {
        return Reply::thrown(USAGE);
    };
    let dir = (env.repo_root)(env.cwd).unwrap_or_else(|| env.cwd.to_path_buf());
    let read = |name: &str| (env.read_file)(&dir.join(name));
    let patches = match comment_patches(&resolve(env.cwd, file), &read) {
        Ok(patches) => patches,
        Err(CommentError::Unusable(problems)) => {
            return Reply::json(
                1,
                &json!({"ok": false, "error": "unusable proposals", "problems": problems}),
            );
        }
        Err(CommentError::Failed(message)) => return Reply::thrown(&message),
    };
    let target = dir.to_string_lossy().into_owned();
    let mut items = Vec::new();

    for patch in patches.patches {
        match check(env, &patch.diff, false, Some(&target)) {
            Ok(checked) => items.push(NewProposal {
                dir: checked.dir.to_string_lossy().into_owned(),
                file: checked.file,
                kind: checked.kind,
                why: patch.why,
                diff: patch.diff,
                applied: false,
            }),
            Err(refusal) => return Reply::thrown(&refusal.to_string()),
        }
    }

    if items.is_empty() {
        return Reply::json(
            0,
            &json!({"ok": true, "ids": Vec::<u64>::new(), "dropped": patches.dropped}),
        );
    }

    let mut ids = Vec::new();
    let stored = update_batch::<String>(env.meta, env.ws, |batch| {
        let (next, added) = add(&batch, items);

        ids = added;

        Ok(next)
    });

    match stored {
        Ok(_) => Reply::json(
            0,
            &json!({"ok": true, "ids": ids, "dropped": patches.dropped}),
        ),
        Err(error) => Reply::thrown(&error.to_string()),
    }
}

fn update(env: &Env<'_>, args: &[String]) -> Reply {
    let parsed = match parse(args, &["--why", "--diff", "--patch"], &[], true) {
        Ok(parsed) => parsed,
        Err(refusal) => return Reply::thrown(&refusal.to_string()),
    };
    let id = match parsed.positionals.as_slice() {
        [word] => word.parse::<u64>().ok(),
        _ => None,
    };
    let Some(id) = id else {
        return Reply::thrown(USAGE);
    };
    let Some(old) = read_batch(env.meta, env.ws)
        .proposals
        .into_iter()
        .find(|proposal| proposal.id == id)
    else {
        return Reply::refused(&format!("no proposal {id}"));
    };
    if old.reply.is_some() {
        return Reply::refused(&ModelError::ReplyNotRevisable { id }.to_string());
    }
    let diff = match diff_of(env, &parsed) {
        Ok(diff) => diff,
        Err(reply) => return reply,
    };

    if let Ok(patch) = parse_patch(&diff).as_ref()
        && patch.file != old.file
    {
        return Reply::refused(&format!(
            "proposal {id} is for {}: submit a new proposal for {}",
            old.file, patch.file
        ));
    }

    let checked = match check(env, &diff, old.applied, Some(&old.dir)) {
        Ok(checked) => checked,
        Err(refusal) => return Reply::refused(&refusal.to_string()),
    };
    let why = parsed
        .value("--why")
        .map(str::trim)
        .filter(|text| !text.is_empty());

    match update_batch(env.meta, env.ws, |batch| revise(&batch, id, &diff, why)) {
        Ok(_) => Reply::json(
            0,
            &json!({"ok": true, "id": id, "rev": old.rev.saturating_add(1), "kind": checked.kind}),
        ),
        Err(error) => Reply::refused(&error.to_string()),
    }
}

#[derive(Serialize)]
struct Line {
    id: u64,
    status: Status,
    kind: Kind,
    file: String,
    rev: u64,
}

#[derive(Serialize)]
struct StatusReply {
    #[serde(flatten)]
    outcome: crate::model::Outcome,
    proposals: Vec<Line>,
}

fn status(env: &Env<'_>) -> Reply {
    let batch = read_batch(env.meta, env.ws);
    let proposals = batch
        .proposals
        .iter()
        .map(|proposal| Line {
            id: proposal.id,
            status: proposal.status,
            kind: proposal.kind,
            file: proposal.file.clone(),
            rev: proposal.rev,
        })
        .collect();

    Reply::json(
        0,
        &StatusReply {
            outcome: result_of(&batch),
            proposals,
        },
    )
}

/// Keep that a batch was settled, for the step list: the batch itself is gone.
fn note_proposed(env: &Env<'_>) {
    let now_ms = (env.clock.now_ms)();

    ob_fs::update_progress(env.meta, env.ws, |facts| {
        StepRecord::mark_proposed(facts, now_ms);
    });
}

/// Empties the batch but keeps its next id: a reused id would get the first decision's answer back.
fn clear(env: &Env<'_>) -> Reply {
    let mut held = false;
    let cleared = update_batch::<String>(env.meta, env.ws, |mut batch| {
        if !batch.is_done() {
            return Err("proposals are still open. Review them first".to_owned());
        }

        held = !batch.proposals.is_empty();
        batch.proposals.clear();
        batch.waiter = None;

        Ok(batch)
    });

    if held && cleared.is_ok() {
        note_proposed(env);
    }

    match cleared {
        Ok(_) => Reply::json(0, &json!({"ok": true})),
        Err(UpdateError::Refused(why)) => Reply::refused(&why),
        Err(error) => Reply::thrown(&error.to_string()),
    }
}

/// Removes one open proposal and leaves every file alone, so it refuses a change that is already applied: only the user
/// decides that.
fn withdraw(env: &Env<'_>, args: &[String]) -> Reply {
    let id = match args {
        [word] => word.parse::<u64>().ok(),
        _ => None,
    };
    let Some(id) = id else {
        return Reply::thrown(USAGE);
    };
    let _one_at_a_time = match lock_decisions(env.meta, env.ws) {
        Ok(lock) => lock,
        Err(why) => return Reply::thrown(&why),
    };
    let withdrawn = update_batch::<String>(env.meta, env.ws, |mut batch| {
        let Some(proposal) = batch.proposals.iter().find(|item| item.id == id) else {
            return Err(format!("there is no proposal {id}"));
        };

        if !proposal.is_open() {
            return Err(format!("proposal {id} is already decided"));
        }

        if proposal.applied {
            return Err(format!(
                "proposal {id} is already applied. Only the user can decide it"
            ));
        }

        batch.proposals.retain(|item| item.id != id);

        Ok(batch)
    });

    match withdrawn {
        Ok(_) => Reply::json(0, &json!({"ok": true})),
        Err(UpdateError::Refused(why)) => Reply::refused(&why),
        Err(error) => Reply::thrown(&error.to_string()),
    }
}

fn open(env: &Env<'_>) -> Reply {
    (env.clock.open)().map_or_else(
        || Reply::json(0, &json!({"ok": true})),
        |error| Reply::refused(&error),
    )
}

const DEFAULT_TIMEOUT_SECONDS: u64 = 1800;

fn review_command(env: &Env<'_>, args: &[String]) -> Reply {
    let parsed = match parse(args, &["--timeout-seconds"], &[], false) {
        Ok(parsed) => parsed,
        Err(refusal) => return Reply::thrown(&refusal.to_string()),
    };
    let seconds = parsed
        .value("--timeout-seconds")
        .map_or(Some(DEFAULT_TIMEOUT_SECONDS), |text| {
            text.parse::<u64>().ok().filter(|count| *count >= 1)
        });
    let Some(seconds) = seconds else {
        return Reply::thrown("--timeout-seconds takes a number of seconds, such as 600");
    };

    match review(env.meta, env.ws, seconds, env.clock) {
        Ok(reviewed) => Reply::json(0, &reviewed),
        Err(error) => Reply::refused(&error.to_string()),
    }
}

const MAX_REPLY: usize = 20_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Quote {
    pub place: String,
    pub comments: Vec<(String, String)>,
    pub holds: bool,
}

#[must_use]
pub fn reply(
    meta: &Path,
    ws: &str,
    args: &[String],
    quote: &dyn Fn(&str) -> Result<Quote, String>,
) -> Reply {
    let parsed = match parse(args, &["--body", "--why"], &[], true) {
        Ok(parsed) => parsed,
        Err(refusal) => return Reply::thrown(&refusal.to_string()),
    };
    let [thread] = parsed.positionals.as_slice() else {
        return Reply::thrown(USAGE);
    };
    let body = parsed.value("--body").map_or("", str::trim);
    let why = parsed.value("--why").map_or("", str::trim);

    if body.is_empty() || why.is_empty() {
        return Reply::refused("a reply needs --body and --why");
    }

    if body.len() > MAX_REPLY {
        return Reply::refused(&format!("the reply is longer than {MAX_REPLY} bytes"));
    }
    let quoted = match quote(thread) {
        Ok(quoted) => quoted,
        Err(why) => return Reply::refused(&why),
    };
    let new = NewReply {
        thread: thread.clone(),
        place: quoted.place,
        comments: quoted.comments,
        holds: quoted.holds,
        body: body.replace('\r', ""),
        why: why.to_owned(),
    };
    let mut id = 0;
    let stored = update_batch::<String>(meta, ws, |batch| {
        let (next, added) = add_reply(&batch, new);

        id = added;

        Ok(next)
    });

    match stored {
        Ok(next) => Reply::json(
            0,
            &json!({"ok": true, "id": id, "kind": Kind::Reply, "pending": pending(&next)}),
        ),
        Err(error) => Reply::thrown(&error.to_string()),
    }
}

/// None for a word this crate does not serve.
#[must_use]
pub fn run(argv: &[String], env: &Env<'_>) -> Option<Reply> {
    let (word, rest) = argv.split_first()?;

    match word.as_str() {
        "add" => Some(add_one(env, rest)),
        "add-comments" => Some(add_comments(env, rest)),
        "update" => Some(update(env, rest)),
        "status" => Some(status(env)),
        "clear" => Some(clear(env)),
        "withdraw" => Some(withdraw(env, rest)),
        "open" => Some(open(env)),
        "review" => Some(review_command(env, rest)),
        _ => None,
    }
}
