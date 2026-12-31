//! `overbridge thaw <name> [--prompt text]`: bring an iceboxed workspace back.
//!
//! Dropped worktrees are first restored from the bare clones, all or nothing, files re-scaffolded, then
//! `post-add` and `post-checkout` hooks run.

use ob_ws::LaunchRole;
use serde_json::{Map, Value};

use ob_ws::{Hook, HookContext, thaw_first_message};

use crate::Ctx;
use crate::add::{GIT_LIMIT, get_repo, run_hooks, scaffold};
use crate::args::parse;
use crate::failure::Failure;
use crate::notes::recorded;
use crate::opening::{Opening, log, require_tab};
use crate::state::{git_hooks, read_workspace, require_ws, with_state, workspace};

const USAGE: &str = "usage: overbridge thaw <name> [--prompt text]";

/// A worktree an icebox dropped: the repo, and the branch it had checked out.
struct Dropped {
    repo: String,
    branch: Option<String>,
}

/// The `dropped` list of an `iceboxed` mark; none when it has none.
fn dropped_of(ws: &str, iceboxed: &Value) -> Result<Vec<Dropped>, Failure> {
    let malformed = || {
        Failure::say(format!(
            "{ws} has a malformed iceboxed.dropped in state.json"
        ))
    };
    let entries = match iceboxed.get("dropped") {
        None | Some(Value::Null) => return Ok(Vec::new()),
        Some(Value::Array(entries)) => entries,
        Some(Value::Bool(_) | Value::Number(_) | Value::String(_) | Value::Object(_)) => {
            return Err(malformed());
        }
    };

    entries
        .iter()
        .map(|entry| {
            let repo = entry
                .get("repo")
                .and_then(Value::as_str)
                .ok_or_else(malformed)?;
            let branch = entry
                .get("branch")
                .and_then(Value::as_str)
                .filter(|name| !name.is_empty());

            Ok(Dropped {
                repo: repo.to_owned(),
                branch: branch.map(str::to_owned),
            })
        })
        .collect()
}

/// Cut the worktree of one dropped repo from its bare clone and put it back on its branch.
fn restore_one(
    ctx: &mut Ctx<'_>,
    ws: &str,
    dropped: &Dropped,
    (claimed, hooks): (Option<&str>, ob_git::Hooks),
) -> Result<(), Failure> {
    let spec = get_repo(ctx, &dropped.repo)?;
    let path = ctx.env.root.join(ws).join(&dropped.repo);
    let mut progress = Vec::new();
    let added = ob_git::add_worktree(&ctx.env.root, &spec, &path, GIT_LIMIT, &mut |line| {
        progress.push(line.to_owned());
    });

    for line in progress {
        log(ctx, &line);
    }
    added.map_err(|fault| Failure::say(fault.to_string()))?;

    if let Some(target) = dropped.branch.as_deref().or(claimed) {
        let default = ob_git::default_branch(&ctx.env.root, &spec, GIT_LIMIT)
            .map_err(|fault| Failure::say(fault.to_string()))?;

        ob_git::switch_to(
            &path,
            target,
            &format!("origin/{default}"),
            hooks,
            GIT_LIMIT,
        )
        .map_err(|fault| Failure::say(fault.to_string()))?;
    }

    Ok(())
}

/// Give `ws` its dropped worktrees back. All or nothing: a failure undoes what it made, so the workspace stays iceboxed as it was.
fn restore_worktrees(
    ctx: &mut Ctx<'_>,
    ws: &str,
    record: &Map<String, Value>,
    dropped: &[Dropped],
) -> Result<(), Failure> {
    for entry in dropped {
        let path = ctx.env.root.join(ws).join(&entry.repo);

        if path.exists() {
            return Err(Failure::say(format!(
                "cannot thaw {ws}: {} already exists. Move it away first",
                path.display()
            )));
        }
    }
    let mut made: Vec<&str> = Vec::new();
    let mut failed = None;

    for entry in dropped {
        let claimed = record
            .get("repos")
            .and_then(|repos| repos.get(&entry.repo))
            .and_then(|claim| claim.get("branch"))
            .and_then(Value::as_str)
            .filter(|name| !name.is_empty());

        match restore_one(ctx, ws, entry, (claimed, git_hooks(record))) {
            Ok(()) => made.push(&entry.repo),
            Err(why) => {
                // the worktree git added before its branch switch failed is undone too
                if ctx.env.root.join(ws).join(&entry.repo).exists() {
                    made.push(&entry.repo);
                }
                failed = Some(why);

                break;
            }
        }
    }
    let Some(why) = failed else {
        return Ok(());
    };

    for repo in made {
        undo_one(ctx, ws, repo);
    }

    Err(Failure::say(format!("cannot thaw {ws}: {why}")))
}

/// Remove the worktree `restore_one` made; what cannot be removed is reported.
fn undo_one(ctx: &mut Ctx<'_>, ws: &str, repo: &str) {
    let path = ctx.env.root.join(ws).join(repo);
    let removed = get_repo(ctx, repo).and_then(|spec| {
        ob_git::remove_worktree(&ctx.env.root, &spec, &path, true, GIT_LIMIT)
            .map_err(|fault| Failure::say(fault.to_string()))
    });

    if let Err(why) = removed {
        log(ctx, &format!("could not undo {ws}/{repo}: {why}"));
    }
}

/// The `post-add` and `post-checkout` hooks of the worktrees that were restored.
fn run_restore_hooks(
    ctx: &mut Ctx<'_>,
    ws: &str,
    record: &Map<String, Value>,
    dropped: &[Dropped],
) {
    for entry in dropped {
        let claim = record.get("repos").and_then(|repos| repos.get(&entry.repo));
        let branch = claim
            .and_then(|found| found.get("branch"))
            .and_then(Value::as_str)
            .filter(|name| !name.is_empty());
        let pr = claim
            .and_then(|found| found.get("pr"))
            .and_then(Value::as_u64)
            .filter(|number| *number != 0);

        run_hooks(
            ctx,
            Hook::PostAdd,
            &HookContext {
                ws,
                repo: &entry.repo,
                branch: None,
                pr: None,
            },
        );

        if branch.is_some() {
            run_hooks(
                ctx,
                Hook::PostCheckout,
                &HookContext {
                    ws,
                    repo: &entry.repo,
                    branch,
                    pr,
                },
            );
        }
    }
}

/// Thaw `ws` (whose `record` was just read): leave the icebox, then start its agent, continuing the agent's conversation.
pub(crate) fn thaw(
    ctx: &mut Ctx<'_>,
    ws: &str,
    record: &Map<String, Value>,
    prompt: Option<&str>,
) -> Result<(), Failure> {
    thaw_in(ctx, ws, record, (LaunchRole::Implementer, prompt, true))?;

    if record.get("stranded").is_none_or(Value::is_null) {
        return Ok(());
    }

    // a person revived it: waits that cannot be met must not ice it again at the next rest
    with_state(ctx, |_ctx, state| {
        let record = workspace(state, ws)?;
        record.shift_remove("waits");
        record.shift_remove("stranded");

        Ok(())
    })
}

/// [`thaw`] with the role, prompt and whether to resume.
pub(crate) fn thaw_in(
    ctx: &mut Ctx<'_>,
    ws: &str,
    record: &Map<String, Value>,
    (role, prompt, resume): (LaunchRole, Option<&str>, bool),
) -> Result<(), Failure> {
    let Some(iceboxed) = record.get("iceboxed").filter(|mark| !mark.is_null()) else {
        return Err(Failure::say(format!("{ws} is not paused or iceboxed")));
    };
    let dropped = dropped_of(ws, iceboxed)?;

    restore_worktrees(ctx, ws, record, &dropped)?;
    // before the mark goes, so a failure leaves the next thaw everything to restore and run
    if !dropped.is_empty()
        && let Err(why) = scaffold(ctx, ws)
    {
        for entry in &dropped {
            undo_one(ctx, ws, &entry.repo);
        }

        return Err(why);
    }
    with_state(ctx, |_ctx, state| {
        let record = workspace(state, ws)?;
        // an automatic pause is not the end of what the agent waits for
        let asked = record
            .get("iceboxed")
            .and_then(|mark| mark.get("reason")?.as_str())
            .is_none_or(|reason| matches!(reason, "frozen" | "blocked"));
        record.shift_remove("iceboxed");

        if asked {
            record.shift_remove("waits");
            record.shift_remove("stranded");
        }

        Ok(())
    })?;
    // without the mark it counts once it runs a check
    drop(ob_fs::capacity::mark_thawed(&ctx.env.meta(), ws));

    if !dropped.is_empty() {
        let claimed = read_workspace(ctx, ws)?;

        run_restore_hooks(ctx, ws, &claimed, &dropped);
    }
    start_thawed(ctx, ws, (role, prompt, resume))?;
    log(ctx, &format!("{ws} thawed"));

    Ok(())
}

/// Start the agent of a workspace that has left the icebox.
pub(crate) fn start_thawed(
    ctx: &mut Ctx<'_>,
    ws: &str,
    (role, prompt, resume): (LaunchRole, Option<&str>, bool),
) -> Result<(), Failure> {
    let first = thaw_first_message(prompt);
    let opening = Opening {
        ws,
        prompt: Some(&first),
        resume,
        role,
    };

    require_tab(ctx, &opening)
}

/// `overbridge thaw`.
pub(crate) fn run(ctx: &mut Ctx<'_>, words: &[&str]) -> Result<(), Failure> {
    let parsed = parse(words, &["prompt", "notes"], &[])?;
    let [asked] = parsed.positionals.as_slice() else {
        return Err(Failure::say(USAGE));
    };
    let ws = require_ws(ctx, Some(asked))?;
    let record = read_workspace(ctx, &ws)?;

    let prompt = parsed.value("prompt").filter(|text| !text.is_empty());
    let prompt = match (parsed.value("notes"), prompt) {
        // a workspace that cannot be thawed has no agent to tell the ids to
        (Some(notes), Some(prompt))
            if record.get("iceboxed").is_some_and(|mark| !mark.is_null()) =>
        {
            Some(recorded(ctx, &ws, notes, prompt))
        }
        (_, prompt) => prompt.map(str::to_owned),
    };

    thaw(ctx, &ws, &record, prompt.as_deref())
}
