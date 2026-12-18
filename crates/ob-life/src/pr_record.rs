//! `pr [repo] [--ws name]`: record the pull request of each claimed branch (`recordPr` in `src/commands.ts`).
//!
//! A claim follows HEAD between layers of one gh-stack stack, takes the PR number `gh pr view` finds (or none), and a
//! found PR clears the workspace's cleanup and local-review marks. The post-pr hooks run after the lock is released, so a
//! hook may call overbridge itself.

use std::io::Read as _;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use serde_json::{Map, Value};

use ob_stacks::{Stack, containing, cover, current_branch, local_stacks, worktree_path};
use ob_ws::{Hook, HookContext, Sinks, Site};

use crate::Ctx;
use crate::failure::Failure;
use crate::state::{
    describe, repo_names, repos_of_mut, require_ws, with_state, workspace, workspaces_of,
};

type Record = Map<String, Value>;

/// How long `gh pr view` may run before it is killed.
const GH_LIMIT: Duration = Duration::from_secs(120);

/// A claim that now has a PR: what the post-pr hooks are told.
struct Found {
    repo: String,
    branch: String,
    pr: u64,
}

/// What the words after `pr` name.
struct Words {
    repo: Option<String>,
    ws: Option<String>,
}

/// The option Node names for a short word: `-x` as it is, a group by its first letter.
fn short_name(word: &str) -> String {
    if word.chars().count() == 2 {
        return word.to_owned();
    }

    word.chars().nth(1).into_iter().collect()
}

/// The value of `--ws`: the text after `=`, else the next word, which may not look like an option.
fn ws_value<'word>(
    inline: Option<&'word str>,
    rest: &mut impl Iterator<Item = &'word str>,
) -> Result<&'word str, Failure> {
    if let Some(text) = inline {
        return Ok(text);
    }

    match rest.next() {
        None => Err(Failure::say("Option '--ws <value>' argument missing")),
        Some(next) if next.starts_with('-') => Err(Failure::say(
            "Option '--ws' argument is ambiguous.\nDid you forget to specify the option argument for '--ws'?\nTo specify an option argument starting with a dash use '--ws=-XYZ'.",
        )),
        Some(next) => Ok(next),
    }
}

/// Node's strict `parseArgs` over a command that takes `--ws` and positionals, or its error text.
fn parse(words: &[&str]) -> Result<Words, Failure> {
    let mut found = Words {
        repo: None,
        ws: None,
    };
    let mut rest = words.iter().copied();

    while let Some(word) = rest.next() {
        if word == "--" {
            found.repo = found.repo.or_else(|| rest.next().map(str::to_owned));

            break;
        }
        let Some(long) = word.strip_prefix("--") else {
            if word.starts_with('-') && word.len() > 1 {
                return Err(unknown(&short_name(word)));
            }
            found.repo = found.repo.or_else(|| Some(word.to_owned()));

            continue;
        };
        let (name, inline) = long
            .split_once('=')
            .map_or((long, None), |(name, text)| (name, Some(text)));

        if name != "ws" {
            return Err(unknown(&format!("--{name}")));
        }
        found.ws = Some(ws_value(inline, &mut rest)?.to_owned());
    }

    Ok(found)
}

fn unknown(option: &str) -> Failure {
    Failure::say(format!(
        "Unknown option '{option}'. To specify a positional argument starting with a '-', place it at the end of the command after '--', as in '-- \"{option}\""
    ))
}

/// The number of the open PR for `branch`, as `gh pr view` names it; none when there is none or `gh` fails.
fn pr_number(
    var: &dyn Fn(&str) -> Option<String>,
    tree: &Path,
    branch: &str,
) -> Result<Option<u64>, Failure> {
    let mut gh = Command::new("gh");
    gh.args(["pr", "view", branch, "--json", "number"])
        .current_dir(tree)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());

    if let Some(path) = var("PATH") {
        gh.env("PATH", path);
    }
    let mut child = gh
        .spawn()
        .map_err(|gone| Failure::say(format!("gh pr view: {gone}")))?;
    let Some(status) = ob_spawn::wait_within(&mut child, GH_LIMIT) else {
        return Ok(None);
    };
    let mut text = String::new();

    if !status.success() {
        return Ok(None);
    }
    // a PR number is far under the pipe size, so the finished child's output is all there
    if let Some(mut pipe) = child.stdout.take() {
        pipe.read_to_string(&mut text)
            .map_err(|unreadable| Failure::say(format!("gh pr view: {unreadable}")))?;
    }
    let parsed: Value = serde_json::from_str(&text)
        .map_err(|bad| Failure::say(format!("gh pr view: unreadable reply: {bad}")))?;

    Ok(parsed.get("number").and_then(Value::as_u64))
}

/// A claim's branch: none for a missing, null or empty one.
pub(crate) fn claim_branch(claim: &Record) -> Result<Option<String>, Failure> {
    match claim.get("branch") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => Ok(Some(text.clone()).filter(|branch| !branch.is_empty())),
        Some(other @ (Value::Bool(_) | Value::Number(_) | Value::Array(_) | Value::Object(_))) => {
            Err(Failure::say(format!("state record has branch as {other}")))
        }
    }
}

pub(crate) fn claim_pr(claim: &Record) -> Result<Option<u64>, Failure> {
    match claim.get("pr") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Number(number)) => Ok(number.as_u64()),
        Some(other @ (Value::Bool(_) | Value::String(_) | Value::Array(_) | Value::Object(_))) => {
            Err(Failure::say(format!("state record has pr as {other}")))
        }
    }
}

/// What the claims of the other workspaces on one repo are matched against.
struct Rivals<'rivals> {
    root: &'rivals Path,
    repo: &'rivals str,
    stacks: &'rivals [Stack],
    others: &'rivals Record,
}

impl Rivals<'_> {
    /// `claimOwner`: another workspace whose claim, widened to its worktree head and stacks, overlaps `head`'s cover.
    fn owner(&self, head: &str) -> Result<Option<String>, Failure> {
        let wanted = cover(self.stacks, &[Some(head)], &[]);

        for (rival, record) in self.others {
            let Some(claim) = record
                .get("repos")
                .and_then(Value::as_object)
                .and_then(|repos| repos.get(self.repo))
                .and_then(Value::as_object)
            else {
                continue;
            };
            let checked_out = current_branch(&worktree_path(self.root, rival, self.repo));
            let branch = claim_branch(claim)?;
            let widened = cover(
                self.stacks,
                &[branch.as_deref(), checked_out.as_deref()],
                &[claim_pr(claim)?],
            );

            if widened.overlaps(&wanted) {
                return Ok(Some(rival.clone()));
            }
        }

        Ok(None)
    }
}

/// One claim of workspace `name`: follow HEAD within a stack, then record the PR. The found PR, when there is one.
fn follow(
    ctx: &mut Ctx<'_>,
    claim: &mut Record,
    (name, repo): (&str, &str),
    others: &Record,
) -> Result<Option<Found>, Failure> {
    let root = &ctx.env.root;
    let stacks = local_stacks(root, repo).map_err(|unreadable| {
        Failure::say(format!("{repo}: cannot read its stacks: {unreadable}"))
    })?;
    let tree = worktree_path(root, name, repo);
    let mut branch = claim_branch(claim)?;

    // gh stack up/down/init/add move HEAD between layers; the claim follows it within a stack
    if let Some(head) = current_branch(&tree) {
        let moved = branch.as_deref() != Some(head.as_str());
        let same_stack = branch.as_deref().is_none_or(|held| {
            containing(&stacks, &head)
                .is_some_and(|stack| containing(std::slice::from_ref(stack), held).is_some())
        });

        if let Some(stack) = containing(&stacks, &head).filter(|_found| moved && same_stack) {
            let rivals = Rivals {
                root,
                repo,
                stacks: &stacks,
                others,
            };

            if let Some(owner) = rivals.owner(&head)? {
                return Err(Failure::say(format!(
                    "{repo} stack {} overlaps a claim by workspace {owner}",
                    chain(stack)
                )));
            }
            claim.insert("branch".to_owned(), Value::String(head.clone()));
            branch = Some(head);
        }
    }
    let Some(branch) = branch else {
        return Ok(None);
    };
    let pr = pr_number(ctx.var, &tree, &branch)?;

    match pr {
        Some(number) => {
            claim.insert("pr".to_owned(), Value::from(number));
        }
        None => {
            claim.shift_remove("pr");
        }
    }
    drop(writeln!(
        ctx.err,
        "{name}/{repo} {branch}: {}",
        pr.map_or_else(|| "no PR".to_owned(), |number| format!("PR #{number}"))
    ));

    Ok(pr.map(|number| Found {
        repo: repo.to_owned(),
        branch,
        pr: number,
    }))
}

/// `chain`: `(main) <- a <- b`.
pub(crate) fn chain(stack: &Stack) -> String {
    let mut parts = vec![format!("({})", stack.trunk)];
    parts.extend(stack.layers.iter().map(|layer| layer.branch.clone()));

    parts.join(" <- ")
}

/// Record every claim asked for under the lock; nothing is written when one fails.
fn record(
    ctx: &mut Ctx<'_>,
    state: &mut Value,
    name: &str,
    only: Option<&str>,
) -> Result<Vec<Found>, Failure> {
    let mut others = workspaces_of(state)?.clone();
    others.shift_remove(name);
    let entry = workspace(state, name)?;
    let repos = match only {
        Some(repo) => vec![repo.to_owned()],
        None => repo_names(entry)?,
    };
    let mut found = Vec::new();

    for repo in repos {
        let held = repos_of_mut(entry)?
            .get_mut(&repo)
            .ok_or_else(|| Failure::say(format!("{repo} is not in {name}")))?;
        let shown = describe(Some(held));
        let claim = held.as_object_mut().ok_or_else(|| {
            Failure::say(format!(
                "state record has a claim that is {shown}, not a mapping"
            ))
        })?;

        if let Some(has) = follow(ctx, claim, (name, &repo), &others)? {
            found.push(has);
            entry.shift_remove("cleanup");
            entry.shift_remove("localReview");
        }
    }

    Ok(found)
}

/// The command that runs overbridge, as `OVERBRIDGE_SELF`.
pub(crate) fn own_command(var: &dyn Fn(&str) -> Option<String>) -> String {
    var("OVERBRIDGE_SELF")
        .filter(|text| !text.is_empty())
        .or_else(|| {
            std::env::current_exe()
                .ok()
                .map(|exe| exe.to_string_lossy().into_owned())
        })
        .unwrap_or_default()
}

/// Run the post-pr hooks of each recorded claim; a failing hook is reported and does not fail the command.
fn post_pr(ctx: &mut Ctx<'_>, name: &str, found: &[Found]) {
    let own = own_command(ctx.var);

    for item in found {
        let tree = worktree_path(&ctx.env.root, name, &item.repo);
        let (mut log, mut printed) = (Vec::new(), Vec::new());
        let site = Site {
            root: &ctx.env.root,
            worktree: &tree,
            own: &own,
        };
        let context = HookContext {
            ws: name,
            repo: &item.repo,
            branch: Some(&item.branch),
            pr: Some(item.pr),
        };
        let mut sinks = Sinks {
            log: &mut log,
            err: &mut printed,
        };
        let report = ob_ws::run(&site, Hook::PostPr, &context, &mut sinks);
        drop(report);
        drop(ctx.err.write_all(&log));
        drop(ctx.err.write_all(&printed));
    }
}

/// `overbridge pr [repo] [--ws name]`.
pub(crate) fn run(ctx: &mut Ctx<'_>, words: &[&str]) -> Result<(), Failure> {
    let parsed = parse(words)?;
    let name = require_ws(ctx, parsed.ws.as_deref())?;
    let only = parsed.repo;
    let found = with_state(ctx, |ctx, state| record(ctx, state, &name, only.as_deref()))?;
    post_pr(ctx, &name, &found);

    Ok(())
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use serde_json::json;

    use super::{Record, claim_branch, claim_pr};

    fn claim(value: &serde_json::Value) -> Record {
        value.as_object().cloned().unwrap_or_default()
    }

    #[test]
    fn a_claim_of_an_odd_shape_is_a_message_naming_the_field() {
        assert_eq!(
            claim_branch(&claim(&json!({"branch": 5}))).map_err(|failure| failure.to_string()),
            Err("state record has branch as 5".to_owned())
        );
        assert_eq!(
            claim_pr(&claim(&json!({"pr": "7"}))).map_err(|failure| failure.to_string()),
            Err("state record has pr as \"7\"".to_owned())
        );
        assert_eq!(
            claim_pr(&claim(&json!({"pr": 7}))).map_err(|failure| failure.to_string()),
            Ok(Some(7))
        );
    }
}
