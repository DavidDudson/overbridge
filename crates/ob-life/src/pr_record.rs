//! `pr [repo] [--ws name] [--shipped text]`: record each claimed branch's pull request, and what shipped.
//!
//! A claim follows HEAD between layers of one gh-stack stack, takes the PR number `gh pr view` finds (or none); a
//! found PR clears the cleanup and local-review marks. Post-pr hooks run after the lock is released, so they may
//! call overbridge.

use std::collections::BTreeSet;
use std::path::Path;
use std::time::Duration;

use serde_json::{Map, Value};

use ob_forge::strip_listen_hint;
use ob_fs::outcome;
use ob_ghcli::{CliError, GhCall, GhProcess, GhRunner as _};
use ob_shellview::holds_secret;
use ob_stacks::{Stack, containing, cover, current_branch, local_stacks, worktree_path};
use ob_ws::{Hook, HookContext, Sinks, Site};

use crate::Ctx;
use crate::failure::Failure;
use crate::pr_labels;
use crate::state::{repo_names, require_ws, with_state, workspace, workspaces_in};

type Record = Map<String, Value>;

/// How long `gh pr view` may run before it is killed.
const GH_LIMIT: Duration = Duration::from_secs(120);

/// A claim that now has a PR: what the post-pr hooks are told.
pub(crate) struct Found {
    pub(crate) repo: String,
    pub(crate) branch: String,
    pub(crate) pr: u64,
}

/// What the words after `pr` name.
struct Words {
    repo: Option<String>,
    ws: Option<String>,
    shipped: Option<String>,
}

/// The option Node names for a short word: `-x` as it is, a group by its first letter.
fn short_name(word: &str) -> String {
    if word.chars().count() == 2 {
        return word.to_owned();
    }

    word.chars().nth(1).into_iter().collect()
}

/// The value of `--{name}`: the text after `=`, else the next word, which may not look like an option.
fn value<'word>(
    name: &str,
    inline: Option<&'word str>,
    rest: &mut impl Iterator<Item = &'word str>,
) -> Result<&'word str, Failure> {
    if let Some(text) = inline {
        return Ok(text);
    }

    match rest.next() {
        None => Err(Failure::say(format!(
            "Option '--{name} <value>' argument missing"
        ))),
        Some(next) if next.starts_with('-') => Err(Failure::say(format!(
            "Option '--{name}' argument is ambiguous.\nDid you forget to specify the option argument for '--{name}'?\nTo specify an option argument starting with a dash use '--{name}=-XYZ'."
        ))),
        Some(next) => Ok(next),
    }
}

/// Node's strict `parseArgs` over a command that takes `--ws`, `--shipped` and positionals, or its error text.
fn parse(words: &[&str]) -> Result<Words, Failure> {
    let mut found = Words {
        repo: None,
        ws: None,
        shipped: None,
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
        let slot = match name {
            "ws" => &mut found.ws,
            "shipped" => &mut found.shipped,
            _ => return Err(unknown(&format!("--{name}"))),
        };

        *slot = Some(value(name, inline, &mut rest)?.to_owned());
    }

    Ok(found)
}

fn unknown(option: &str) -> Failure {
    Failure::say(format!(
        "Unknown option '{option}'. To specify a positional argument starting with a '-', place it at the end of the command after '--', as in '-- \"{option}\""
    ))
}

/// A lookup that found no answer.
struct Unread {
    why: String,
    timed_out: bool,
}

impl From<CliError> for Unread {
    fn from(fault: CliError) -> Self {
        let why = fault.exit().map_or_else(
            || fault.to_string(),
            |exit| {
                let line = exit.stderr.lines().next().unwrap_or_default().trim();

                if line.is_empty() { "gh failed" } else { line }.to_owned()
            },
        );

        Self {
            why,
            timed_out: matches!(fault, CliError::TimedOut(_)),
        }
    }
}

/// The listing's answer for a lookup that failed; a timeout would only repeat on it.
fn relisted(
    timed_out: bool,
    list: impl FnOnce() -> Result<Option<u64>, CliError>,
) -> Result<Option<u64>, ()> {
    (!timed_out).then(list).and_then(Result::ok).ok_or(())
}

fn viewed(
    var: &dyn Fn(&str) -> Option<String>,
    tree: &Path,
    branch: &str,
) -> Result<Option<u64>, Unread> {
    match asked(var, tree, &["pr", "view", branch, "--json", "number"]) {
        Ok(text) => serde_json::from_str::<Value>(&text)
            .map(|parsed| parsed.get("number").and_then(Value::as_u64))
            .map_err(|bad| Unread {
                why: bad.to_string(),
                timed_out: false,
            }),
        Err(CliError::NoPullRequest(_)) => Ok(None),
        Err(fault) => Err(fault.into()),
    }
}

fn listed(
    var: &dyn Fn(&str) -> Option<String>,
    tree: &Path,
    branch: &str,
) -> Result<Option<u64>, CliError> {
    let head = format!("head={{owner}}:{branch}");
    let args = [
        "api",
        "-X",
        "GET",
        "repos/{owner}/{repo}/pulls",
        "-F",
        &head,
        "-f",
        "state=all",
        "--jq",
        r#"([.[] | select(.state == "open")][0] // .[0]).number // empty"#,
    ];

    asked(var, tree, &args).map(|text| text.trim().parse().ok())
}

pub(crate) fn asked(
    var: &dyn Fn(&str) -> Option<String>,
    tree: &Path,
    args: &[&str],
) -> Result<String, CliError> {
    let path = var("PATH");
    let call = GhCall::new(args, GH_LIMIT)
        .in_dir(tree)
        .with_path(path.as_deref());

    GhProcess::default().run(&call).map(|out| out.stdout)
}

/// A claim's branch: none for a missing, null or empty one.
pub(crate) fn claim_branch(claim: &Record) -> Result<Option<String>, Failure> {
    match claim.get("branch") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => Ok(Some(text.clone()).filter(|branch| !branch.is_empty())),
        Some(Value::Bool(_) | Value::Number(_) | Value::Array(_) | Value::Object(_)) => {
            Err(Failure::Fallback)
        }
    }
}

pub(crate) fn claim_pr(claim: &Record) -> Result<Option<u64>, Failure> {
    match claim.get("pr") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Number(number)) => Ok(number.as_u64()),
        Some(Value::Bool(_) | Value::String(_) | Value::Array(_) | Value::Object(_)) => {
            Err(Failure::Fallback)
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
    /// Another workspace whose claim, widened to its worktree head and stacks, overlaps `head`'s cover.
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
) -> Result<Result<Option<Found>, String>, Failure> {
    let root = &ctx.env.root;
    let stacks = local_stacks(root, repo).map_err(|_unreadable| Failure::Fallback)?;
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
        return Ok(Ok(None));
    };
    let pr = match viewed(ctx.var, &tree, &branch) {
        Ok(number) => number,
        Err(Unread { why, timed_out }) => {
            match relisted(timed_out, || listed(ctx.var, &tree, &branch)) {
                Ok(Some(number)) => Some(number),
                Ok(None) if claim_pr(claim)?.is_none() => None,
                Ok(None) | Err(()) => {
                    return Ok(Err(format!(
                        "could not look up the PR of {repo} {branch}, so its record is unchanged: {why}"
                    )));
                }
            }
        }
    };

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

    Ok(Ok(pr.map(|number| Found {
        repo: repo.to_owned(),
        branch,
        pr: number,
    })))
}

/// The stack as `(main) <- a <- b`.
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
) -> Result<(Vec<Found>, Vec<String>), Failure> {
    let mut others = workspaces_in(state)
        .ok_or(Failure::Fallback)?
        .fields()
        .clone();
    others.shift_remove(name);
    let entry = workspace(state, name)?;
    let repos = match only {
        Some(repo) => vec![repo.to_owned()],
        None => repo_names(entry)?,
    };
    let mut found = Vec::new();
    let mut failed = Vec::new();

    for repo in repos {
        let claim = entry
            .get_mut("repos")
            .and_then(Value::as_object_mut)
            .ok_or(Failure::Fallback)?
            .get_mut(&repo)
            .ok_or_else(|| Failure::say(format!("{repo} is not in {name}")))?
            .as_object_mut()
            .ok_or(Failure::Fallback)?;

        let before = claim.clone();

        match follow(ctx, claim, (name, &repo), &others)? {
            Ok(Some(has)) => {
                found.push(has);
                entry.shift_remove("cleanup");
                entry.shift_remove("localReview");
            }
            Ok(None) => {}
            Err(why) => {
                *claim = before;
                failed.push(why);
            }
        }
    }

    Ok((found, failed))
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
            vocabulary: ctx.env.vocabulary,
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

/// A bounded `gh api` call on the PR's own endpoint in `tree`; its output when it succeeds.
fn gh_body(var: &dyn Fn(&str) -> Option<String>, tree: &Path, args: &[&str]) -> Option<String> {
    let words: Vec<&str> = std::iter::once("api").chain(args.iter().copied()).collect();

    asked(var, tree, &words).ok()
}

/// Take `gh`'s agent hint out of each recorded PR's body. A review workspace posts nothing to GitHub.
fn clean_bodies(ctx: &mut Ctx<'_>, name: &str, found: &[Found]) {
    for item in found {
        let tree = worktree_path(&ctx.env.root, name, &item.repo);

        for pr in stack_prs(&ctx.env.root, item) {
            clean_body(ctx, &tree, pr);
        }
    }
}

/// The PR of a claim and of every other layer of its stack.
fn stack_prs(root: &Path, item: &Found) -> BTreeSet<u64> {
    let stacks = local_stacks(root, &item.repo).unwrap_or_default();
    let layers = containing(&stacks, &item.branch).map(|stack| stack.layers.iter());

    layers
        .into_iter()
        .flatten()
        .filter_map(|layer| layer.pr)
        .chain([item.pr])
        .collect()
}

fn clean_body(ctx: &mut Ctx<'_>, tree: &Path, pr: u64) {
    let path = format!("repos/{{owner}}/{{repo}}/pulls/{pr}");
    let Some(clean) = gh_body(ctx.var, tree, &[&path, "--jq", ".body // \"\""])
        .and_then(|body| strip_listen_hint(&body))
    else {
        return;
    };
    let field = format!("body={clean}");
    let outcome = gh_body(ctx.var, tree, &["-X", "PATCH", &path, "-f", &field]).map_or_else(
        || "could not remove gh's agent hint from",
        |_reply| "removed gh's agent hint from",
    );

    drop(writeln!(ctx.err, "{outcome} the body of PR #{pr}"));
}

/// The one repo a note is about, asked before anything is read or written.
fn shipped_repo(ctx: &mut Ctx<'_>, name: &str, only: Option<&str>) -> Result<String, Failure> {
    only.map_or_else(
        || {
            with_state(ctx, |_, state| {
                match repo_names(workspace(state, name)?)?.as_slice() {
                    [one] => Ok(one.clone()),
                    _ => Err(Failure::say("--shipped needs a repo: name one")),
                }
            })
        },
        |repo| Ok(repo.to_owned()),
    )
}

/// Keep the note on the claimed layer of its repo, in the outcome record.
fn keep_shipped(ctx: &Ctx<'_>, name: &str, repo: &str, note: &str) -> Result<(), Failure> {
    let note = if holds_secret(note) {
        "[redacted]".to_owned()
    } else {
        outcome::clipped(note.trim())
    };

    outcome::update(&ctx.env.meta(), name, repo, ctx.now_ms, |layer| {
        layer.shipped = Some(note).filter(|note| !note.is_empty());
    })
    .map_err(|error| Failure::say(format!("could not record what shipped: {error}")))
}

/// `overbridge pr [repo] [--ws name] [--shipped text]`.
pub(crate) fn run(ctx: &mut Ctx<'_>, words: &[&str]) -> Result<(), Failure> {
    let parsed = parse(words)?;
    let name = require_ws(ctx, parsed.ws.as_deref())?;
    let only = parsed.repo.clone();
    let noted = parsed
        .shipped
        .as_deref()
        .map(|note| shipped_repo(ctx, &name, only.as_deref()).map(|repo| (repo, note)))
        .transpose()?;
    let ((found, failed), review) = with_state(ctx, |ctx, state| {
        let recorded = record(ctx, state, &name, only.as_deref())?;
        let review = workspace(state, &name)?
            .get("review")
            .is_some_and(|review| !review.is_null());

        Ok((recorded, review))
    })?;

    if let Some((repo, note)) = noted {
        keep_shipped(ctx, &name, &repo, note)?;
    }

    if !review {
        clean_bodies(ctx, &name, &found);
        pr_labels::apply(ctx, &name, &found);
    }
    post_pr(ctx, &name, &found);

    if failed.is_empty() {
        Ok(())
    } else {
        Err(Failure::say(failed.join("; ")))
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use ob_ghcli::GhExit;

    use super::*;

    fn failed() -> CliError {
        CliError::Failed(Box::new(GhExit {
            code: Some(1),
            stdout: String::new(),
            stderr: "gh timed out\nmore".to_owned(),
        }))
    }

    #[rstest]
    #[case::timeout(CliError::TimedOut(GH_LIMIT), "gh timed out after 120s", true)]
    #[case::failure_worded_like_one(failed(), "gh timed out", false)]
    fn only_a_real_timeout_skips_the_listing(
        #[case] fault: CliError,
        #[case] why: &str,
        #[case] skipped: bool,
    ) {
        let unread = Unread::from(fault);

        assert_eq!(
            (
                unread.why.as_str(),
                relisted(unread.timed_out, || Ok(Some(9))).is_err()
            ),
            (why, skipped)
        );
    }
}
