//! `overbridge gh stack submit`: `gh stack submit` behind the ship gate. From the next major, a layer it would
//! open or ready is not one with review feedback, a base conflict or a failing check, and no layer it pushes
//! has an undecided finding.

use std::path::Path;
use std::time::Duration;

use ob_ghcli::{GhCall, GhProcess, GhRunner as _, RateGate, system_clock};
use ob_stacks::{Layer, Stack, containing, current_branch, local_stacks};
use ob_work::ship_block::{self, At, GitTree, PR_FIELDS, ReadError, Reads};
use serde_json::Value;

use crate::Ctx;
use crate::failure::Failure;
use crate::gh_pr::{slug_of, split_in, target};
use crate::hosted::SessionApi as _;
use crate::pr_record;

/// A submit pushes every layer before it writes the PRs.
const LIMIT: Duration = Duration::from_secs(600);

const USAGE: &str = "usage: overbridge gh stack submit [--in <repo>] [--auto] [--open] [--no-atomic] [--remote <name>]";

/// What the submit does to a layer's PR.
enum Layered {
    /// Its PR merged, so nothing is pushed for it.
    Merged,
    /// No PR yet: the submit opens one.
    New,
    /// An open draft.
    Draft(Value),
    /// Open and already up for review: only pushed.
    Ready,
}

fn layered(reads: Reads<'_>, submit: &Submit<'_>, layer: &Layer) -> Result<Layered, ReadError> {
    let branch = layer.branch.as_str();
    let fields = format!("{PR_FIELDS},isDraft,isCrossRepository,headRepositoryOwner");
    let reply = (reads.gh)(&[
        "pr", "list", "-R", reads.repo, "--head", branch, "--state", "all", "--limit", "20",
        "--json", &fields,
    ])?;
    let found: Vec<Value> =
        serde_json::from_str(&reply).map_err(|err| ReadError::Reply(err.to_string()))?;
    let owner = submit.heads.split('/').next().unwrap_or_default();
    let own = || {
        found.iter().filter(|pr| {
            pr.get("isCrossRepository") != Some(&Value::Bool(true))
                || pr
                    .pointer("/headRepositoryOwner/login")
                    .and_then(Value::as_str)
                    .is_some_and(|login| login.eq_ignore_ascii_case(owner))
        })
    };
    let state = |pr: &Value| pr.get("state").and_then(Value::as_str).map(str::to_owned);
    let tip = reads.tree.local_tip(&submit.at.dir, branch).ok();
    // a merged PR of an earlier branch with this name says nothing about this layer
    let merged = |pr: &Value| {
        state(pr).as_deref() == Some("MERGED")
            && (layer
                .pr
                .is_some_and(|number| pr.get("number").and_then(Value::as_u64) == Some(number))
                || tip.as_deref() == pr.get("headRefOid").and_then(Value::as_str))
    };

    Ok(
        match own().find(|pr| state(pr).as_deref() == Some("OPEN")) {
            Some(pr) if pr.get("isDraft") == Some(&Value::Bool(false)) => Layered::Ready,
            Some(pr) => Layered::Draft(pr.clone()),
            None if own().any(merged) => Layered::Merged,
            None => Layered::New,
        },
    )
}

/// The submit the gate judges: `readies` is `--open`, and `heads` the repo the layers are pushed to.
struct Submit<'a> {
    at: &'a At,
    heads: &'a str,
    stack: &'a Stack,
    readies: bool,
}

/// Why the stack may not be submitted: the first layer that holds it, bottom first.
fn stack_hold(
    reads: Reads<'_>,
    submit: &Submit<'_>,
    findings: impl Fn(&Layer) -> Option<String>,
) -> Option<String> {
    let &Submit {
        at,
        heads,
        stack,
        readies,
    } = submit;
    let mut base = (stack.trunk.as_str(), false);

    for layer in &stack.layers {
        let branch = layer.branch.as_str();
        let found = match layered(reads, submit, layer) {
            Ok(found) => found,
            Err(why) => return Some(format!("could not read the PR of `{branch}`: {why}")),
        };
        if matches!(found, Layered::Merged) {
            continue;
        }
        if let Some(why) = findings(layer) {
            return Some(why);
        }
        let blockers = match found {
            Layered::New => ship_block::local_blockers(reads, at, heads, branch, base),
            // readied as the remote has it, and pushed as it is here
            Layered::Draft(pr) if readies => Some(ship_block::pr_blockers(reads, Some(at), &pr))
                .filter(|found| !found.is_empty())
                .unwrap_or_else(|| ship_block::local_blockers(reads, at, heads, branch, base)),
            Layered::Draft(_) | Layered::Ready | Layered::Merged => Vec::new(),
        };
        if let Some(why) = ship_block::blocked(&blockers) {
            return Some(format!(
                "`{branch}`: {why}, with `gh stack push` when this submit is held"
            ));
        }
        base = (branch, true);
    }

    None
}

/// The words for `gh`, refusing a flag the gate does not know the effect of.
fn submit_words(words: &[String]) -> Result<Vec<&str>, Failure> {
    let flags = words.get(2..).unwrap_or_default();
    let mut rest = flags.iter().map(String::as_str);

    while let Some(word) = rest.next() {
        match word {
            "--auto" | "--open" | "--no-atomic" => {}
            "--remote" if rest.next().is_some() => {}
            _ if word.starts_with("--remote=") => {}
            _ => return Err(Failure::say(USAGE)),
        }
    }

    Ok(["stack", "submit"]
        .into_iter()
        .chain(flags.iter().map(String::as_str))
        .collect())
}

/// [`stack_hold`] over the real `gh`, `git` and workspace.
fn live_hold(
    ctx: &Ctx<'_>,
    dir: &Path,
    (ws, repo): (&str, &str),
    readies: bool,
    path: Option<&str>,
) -> Option<String> {
    let gh = |args: &[&str]| {
        let call = GhCall::new(args, LIMIT).in_dir(dir).with_path(path);

        GhProcess::default()
            .run(&call)
            .map(|out| out.stdout)
            .map_err(|failure| ReadError::Gh(failure.to_string()))
    };
    let stacks = local_stacks(&ctx.env.root, repo).ok();
    let stack = current_branch(dir)
        .zip(stacks.as_ref())
        .and_then(|(branch, stacks)| containing(stacks, &branch));
    let Some(stack) = stack else {
        return Some(
            "cannot tell which layers this submit pushes. Run it from the repo's folder on a stack branch".to_owned(),
        );
    };
    let (Some(slug), Some(heads)) = (ship_block::base_repo(&gh), slug_of(dir)) else {
        return Some("could not tell which repo this ships to".to_owned());
    };
    let Some(at) =
        ship_block::locate(&GitTree, &ctx.env.root, Some(dir), &slug).filter(|at| at.dir == dir)
    else {
        return Some(format!(
            "the worktree has no remote of {slug} to test a merge against"
        ));
    };
    // a review thread's finding names the repo as GitHub does
    let remote_name = slug.rsplit('/').next();
    let names: Vec<&str> = std::iter::once(repo).chain(remote_name).collect();
    let meta = ctx.env.meta();
    let reads = Reads {
        bots: ctx.bots,
        forge: ctx.forge,
        gh: &gh,
        tree: &GitTree,
        repo: &slug,
    };

    let submit = Submit {
        at: &at,
        heads: &heads,
        stack,
        readies,
    };

    stack_hold(reads, &submit, |layer| {
        let found = ob_work::undecided(&meta, ws, &names, &layer.branch, layer.pr);

        ob_work::refusal(&layer.branch, &found)
    })
}

pub(crate) fn run(ctx: &mut Ctx<'_>, args: &[&str]) -> Result<i32, Failure> {
    let Some((&"submit", rest)) = args.split_first() else {
        return Err(Failure::say(USAGE));
    };
    let (words, named) = split_in("submit", rest)?;
    let words = submit_words(&words)?;
    let (dir, held) = target(ctx, named.as_deref())?;

    if let Some(hold) = RateGate::for_process(system_clock())
        .hold(0)
        .filter(|hold| hold.hard)
    {
        return Err(Failure::say(hold.reason));
    }
    let path = (ctx.var)("PATH");

    if crate::next_major(ctx) {
        let Some((ws, repo)) = &held else {
            return Err(Failure::say(
                "a stack is submitted from the workspace that holds it",
            ));
        };
        let readies = words.contains(&"--open");

        if let Some(why) = live_hold(ctx, &dir, (ws, repo), readies, path.as_deref()) {
            return Err(Failure::say(why));
        }
    }
    ob_work::private::gh(&ctx.env.root, &words, &dir, None).map_err(Failure::say)?;
    let call = GhCall::new(&words, LIMIT)
        .in_dir(&dir)
        .with_path(path.as_deref());
    let done = GhProcess::default().run_bytes(&call);

    // a failed submit may still have written something
    if let (Some(obd), Some(slug)) = (ctx.obd, slug_of(&dir)) {
        let ws = held
            .as_ref()
            .map_or_else(String::new, |(ws, _)| format!("&ws={ws}"));

        drop(obd.call("POST", &format!("/gh/invalidate?repo={slug}{ws}"), None));
    }
    let done = done.map_err(|err| Failure::say(err.to_string()))?;
    let wrote = ctx
        .out
        .write_all(&done.stdout)
        .and_then(|()| ctx.err.write_all(&done.stderr));
    let code = done.code.unwrap_or(1);

    if code == 0
        && let Some((ws, repo)) = &held
        && let Err(failure) = pr_record::run(ctx, &[repo, "--ws", ws])
    {
        let why = match failure {
            Failure::Message(why) => why,
            Failure::Reported | Failure::Fallback => "the workspace state was not read".to_owned(),
        };
        drop(writeln!(
            ctx.err,
            "overbridge: the stack is submitted but not recorded: {why}. Run `overbridge pr {repo}`"
        ));
    }

    Ok(if wrote.is_ok() { code } else { 1 })
}

#[cfg(test)]
mod tests;
