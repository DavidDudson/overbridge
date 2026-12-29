//! `overbridge checkout [repo] <branch|#pr|url> [--ws name]`: claim a branch or PR and switch the worktree to it,
//! first adding a repo the workspace lacks. No base or re-bind flags.

use std::path::Path;
use std::time::Duration;

use ob_stacks::{
    Stack, containing, cover, current_branch, display_stacks, local_stacks, worktree_path,
};
use ob_ws::{Hook, HookContext};
use serde_json::{Map, Value};

use crate::Ctx;
use crate::add::{add_repo, get_repo, run_hooks};
use crate::args::parse;
use crate::checkout_pr::{Gh, parse_pr_ref};
use crate::failure::Failure;
use crate::opening::log;
use crate::order::is_removing;
use crate::pr_record::{chain, claim_branch, claim_pr};
use crate::state::{git_hooks, read_workspace, require_ws, with_state, workspace};

const USAGE: &str = "usage: overbridge checkout <repo> <branch|#pr>";

/// How long a git call may run.
const GIT_LIMIT: Duration = Duration::from_mins(15);

/// What a reference resolves to.
struct Target {
    branch: String,
    pr: Option<u64>,
    url: Option<String>,
    base: String,
    /// The GitHub stack the PR is in, when `gh stack` can pull it.
    remote: Option<Stack>,
    hooks: ob_git::Hooks,
}

/// A `GitFailure` as a command failure.
fn git_said(fault: &ob_git::GitFailure) -> Failure {
    Failure::say(fault.to_string())
}

/// The branch, PR and base `reference` names in `tree`: a PR selector is looked up on GitHub, anything else must be a valid branch name.
fn resolve_target(
    ctx: &mut Ctx<'_>,
    tree: &Path,
    reference: &str,
    default_base: String,
    hooks: ob_git::Hooks,
) -> Result<Target, Failure> {
    let mut target = Target {
        branch: reference.to_owned(),
        pr: None,
        url: None,
        base: default_base,
        remote: None,
        hooks,
    };
    let Some(selector) = parse_pr_ref(reference) else {
        if !ob_git::is_branch_name(reference, GIT_LIMIT) {
            return Err(Failure::say(format!("invalid branch name '{reference}'")));
        }

        return Ok(target);
    };
    let gh = Gh {
        var: ctx.var,
        dir: tree,
    };
    let info = gh.pr_info(&selector)?;

    target.pr = Some(info.number);
    target.url = Some(info.url);
    target.branch = info.head;

    if info.cross_repository {
        // a fork PR: track the PR head under a local pr-N branch
        target.branch = format!("pr-{}", info.number);
        target.base = format!("refs/remotes/origin/pr/{}", info.number);
        ob_git::fetch_pull_head(tree, info.number, &target.base, hooks, GIT_LIMIT)
            .map_err(|fault| git_said(&fault))?;

        return Ok(target);
    }
    target.remote = gh.remote_stack(info.number);

    if let Some(stack) = target
        .remote
        .as_ref()
        .filter(|_stacked| hooks == ob_git::Hooks::Run && !gh.has_stack())
    {
        let number = stack
            .number
            .map_or_else(String::new, |count| count.to_string());

        log(
            ctx,
            &format!(
                "PR #{} is part of stack #{number}. Install gh-stack to pull every layer",
                info.number
            ),
        );
        target.remote = None;
    }

    Ok(target)
}

/// What to add to a claim refusal when `owner` is being removed, which frees its claims once it is gone.
pub(crate) fn holder_note(ctx: &Ctx<'_>, state: &Value, owner: &str) -> String {
    let removing = state
        .pointer(&format!(
            "/workspaces/{}",
            owner.replace('~', "~0").replace('/', "~1")
        ))
        .and_then(Value::as_object)
        .is_some_and(|record| is_removing(record, ctx.now_ms));

    if removing {
        format!(" ({owner} is being removed. Rerun once it is gone)")
    } else {
        String::new()
    }
}

/// Another workspace whose claim on `repo`, widened to its worktree head and stacks, overlaps `want`.
pub(crate) fn claim_owner(
    ctx: &Ctx<'_>,
    state: &Value,
    (ws, repo): (&str, &str),
    stacks: &[Stack],
    want: &ob_stacks::Cover,
) -> Result<Option<String>, Failure> {
    let rivals = state
        .get("workspaces")
        .and_then(Value::as_object)
        .ok_or(Failure::Fallback)?;

    for (rival, record) in rivals {
        let Some(claim) = record
            .get("repos")
            .and_then(Value::as_object)
            .and_then(|repos| repos.get(repo))
            .and_then(Value::as_object)
            .filter(|_held| rival != ws)
        else {
            continue;
        };
        let checked_out = current_branch(&worktree_path(&ctx.env.root, rival, repo));
        let branch = claim_branch(claim)?;
        let held = cover(
            stacks,
            &[branch.as_deref(), checked_out.as_deref()],
            &[claim_pr(claim)?],
        );

        if held.overlaps(want) {
            return Ok(Some(rival.clone()));
        }
    }

    Ok(None)
}

/// What a claim moved from, recorded when `start` re-binds a workspace to an item.
#[derive(Clone, Debug)]
pub(crate) struct ReboundFrom {
    pub(crate) branch: String,
    pub(crate) pr: Option<u64>,
}

/// What `start` changes about a checkout: the base a new branch is cut from, the claim it moved from, and whether to fetch first.
#[derive(Clone, Debug)]
pub(crate) struct Options<'opts> {
    /// A new branch starts here instead of at origin's default branch.
    pub(crate) base: Option<&'opts str>,
    pub(crate) rebound_from: Option<ReboundFrom>,
    /// Whether the bare clone is fetched first; a caller that just fetched says no.
    pub(crate) fetch: bool,
}

impl Options<'_> {
    /// What a plain `overbridge checkout` does.
    pub(crate) const fn plain() -> Self {
        Self {
            base: None,
            rebound_from: None,
            fetch: true,
        }
    }
}

/// Pull every layer of the stack `url` is in into `tree`; a failure frees a branch it took.
fn pull_stack(gh: &Gh<'_>, tree: &Path, target: &Target, url: &str) -> Result<(), Failure> {
    // gh stack needs a current branch, and a freshly added worktree is detached
    let detached = current_branch(tree).is_none();

    if detached {
        ob_git::switch_to(tree, &target.branch, &target.base, target.hooks, GIT_LIMIT)
            .map_err(|fault| git_said(&fault))?;
    }
    let pulled = gh.stack_checkout(url);

    if pulled.is_err() && detached {
        ob_git::detach(tree, GIT_LIMIT).map_err(|fault| git_said(&fault))?;
    }

    pulled
}

/// Claim `target` for `ws` and switch the worktree to it, in one state change so a rival claim is seen.
fn claim_target(
    ctx: &mut Ctx<'_>,
    (ws, repo): (&str, &str),
    target: &Target,
    (rebound_from, base): (Option<&ReboundFrom>, Option<&str>),
) -> Result<(), Failure> {
    let tree = worktree_path(&ctx.env.root, ws, repo);

    with_state(ctx, |ctx, state| {
        // read under the lock, so a stack another checkout records inside its lock is seen here
        let stacks =
            local_stacks(&ctx.env.root, repo).map_err(|fault| Failure::say(fault.to_string()))?;
        let mut branches = vec![Some(target.branch.as_str())];

        branches.extend(
            target
                .remote
                .iter()
                .flat_map(|stack| stack.layers.iter().map(|layer| Some(layer.branch.as_str()))),
        );
        let want = cover(&stacks, &branches, &[target.pr]);

        if let Some(owner) = claim_owner(ctx, state, (ws, repo), &stacks, &want)? {
            let note = holder_note(ctx, state, &owner);
            let what = target.pr.map_or_else(
                || target.branch.clone(),
                |number| format!("PR #{number} ({})", target.branch),
            );

            return Err(Failure::say(format!(
                "{repo} {what} (or its stack or issue) is claimed by workspace {owner}{note}"
            )));
        }
        let gh = Gh {
            var: ctx.var,
            dir: &tree,
        };

        match (&target.remote, &target.url) {
            // a URL, because gh stack reads a bare number as a stack number first
            // gh stack runs its own git, which would run hooks
            (Some(_), Some(url)) if target.hooks == ob_git::Hooks::Run => {
                pull_stack(&gh, &tree, target, url)?;
            }
            _ => {
                ob_git::switch_to(&tree, &target.branch, &target.base, target.hooks, GIT_LIMIT)
                    .map_err(|fault| git_said(&fault))?;
            }
        }
        let mut claim = Map::new();

        claim.insert("branch".to_owned(), Value::String(target.branch.clone()));

        if let Some(number) = target.pr.or_else(|| gh.pr_for_branch(&target.branch)) {
            claim.insert("pr".to_owned(), Value::from(number));
        }

        // a rebind's base is `HEAD`, which is no branch to target
        if let Some(branch) = base.and_then(|base| base.strip_prefix("origin/")) {
            claim.insert("base".to_owned(), Value::String(branch.to_owned()));
        }

        if let Some(from) = rebound_from {
            let mut origin = Map::new();

            origin.insert("branch".to_owned(), Value::String(from.branch.clone()));

            if let Some(number) = from.pr {
                origin.insert("pr".to_owned(), Value::from(number));
            }
            claim.insert("reboundFrom".to_owned(), Value::Object(origin));
        }
        let record = workspace(state, ws)?;

        record
            .get_mut("repos")
            .and_then(Value::as_object_mut)
            .ok_or_else(|| Failure::say(format!("{ws} has no repos map in state.json")))?
            .insert(repo.to_owned(), Value::Object(claim));
        record.shift_remove("cleanup");
        record.shift_remove("localReview");

        Ok(())
    })
}

/// The repo and reference the words name: with one word the workspace's only repo is the repo.
fn repo_and_reference<'words>(
    positionals: &'words [String],
    owned: &'words [String],
) -> Result<(&'words str, &'words str), Failure> {
    let mut words = positionals.iter().map(String::as_str);
    let (first, second) = (words.next(), words.next());
    let (repo, reference) = match (first, second) {
        (Some(only), None) if !only.is_empty() => match owned {
            [held] => (held.as_str(), only),
            [] | [_, _, ..] => return Err(Failure::say(USAGE)),
        },
        (repo, reference) => (repo.unwrap_or(""), reference.unwrap_or("")),
    };

    if repo.is_empty() || reference.is_empty() {
        return Err(Failure::say(USAGE));
    }

    Ok((repo, reference))
}

/// `overbridge checkout`.
pub(crate) fn run(ctx: &mut Ctx<'_>, words: &[&str]) -> Result<(), Failure> {
    let parsed = parse(words, &["ws"], &[])?;
    let ws = require_ws(ctx, parsed.value("ws"))?;
    let record = read_workspace(ctx, &ws)?;
    let owned: Vec<String> = record
        .get("repos")
        .and_then(Value::as_object)
        .ok_or_else(|| Failure::say(format!("{ws} has no repos map in state.json")))?
        .keys()
        .cloned()
        .collect();
    let (repo, reference) = repo_and_reference(&parsed.positionals, &owned)?;
    let added = !owned.iter().any(|held| held == repo);

    if added {
        add_repo(ctx, repo, Some(&ws))?;
    }
    // an add just fetched
    let options = Options {
        fetch: !added,
        ..Options::plain()
    };

    checkout(ctx, (&ws, repo), reference, &options)
}

/// Claim `reference` of `repo` (which `ws` holds) for `ws`, switch its worktree to it and run the `post-checkout` hooks.
pub(crate) fn checkout(
    ctx: &mut Ctx<'_>,
    (ws, repo): (&str, &str),
    reference: &str,
    options: &Options<'_>,
) -> Result<(), Failure> {
    let spec = get_repo(ctx, repo)?;
    let tree = worktree_path(&ctx.env.root, ws, repo);

    if options.fetch {
        let mut said = Vec::new();
        let fetched = ob_git::fetch(&ctx.env.root, &spec, GIT_LIMIT, &mut |line| {
            said.push(line.to_owned());
        });

        for line in said {
            log(ctx, &line);
        }
        fetched.map_err(|fault| git_said(&fault))?;
    }
    let default = ob_git::default_branch(&ctx.env.root, &spec, GIT_LIMIT)
        .map_err(|fault| git_said(&fault))?;
    let base = options
        .base
        .map_or_else(|| format!("origin/{default}"), str::to_owned);
    let hooks = git_hooks(&read_workspace(ctx, ws)?);
    let target = resolve_target(ctx, &tree, reference, base, hooks)?;

    let origin = (options.rebound_from.as_ref(), options.base);

    claim_target(ctx, (ws, repo), &target, origin)?;
    let stacks =
        display_stacks(&ctx.env.root, repo).map_err(|fault| Failure::say(fault.to_string()))?;
    let pr_note = target
        .pr
        .map_or_else(String::new, |number| format!(" (PR #{number})"));
    let stack_note = containing(&stacks, &target.branch)
        .map_or_else(String::new, |stack| format!("\nstack: {}", chain(stack)));

    log(
        ctx,
        &format!("{ws}/{repo} → {}{pr_note}{stack_note}", target.branch),
    );
    let claimed = read_workspace(ctx, ws)?
        .get("repos")
        .and_then(|repos| repos.get(repo))
        .and_then(|claim| claim.get("pr"))
        .and_then(Value::as_u64);
    let context = HookContext {
        ws,
        repo,
        branch: Some(&target.branch),
        pr: claimed,
    };

    run_hooks(ctx, Hook::PostCheckout, &context);

    Ok(())
}
