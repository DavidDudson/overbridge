//! `overbridge prs act <action> <owner/repo#n> [--head <sha>]`: one PR action from the @prs pane.
//!
//! Its message goes to stderr; success exits 0, failure 1. A non-integer run id or a `gh` that cannot start is
//! a plain failure message.

pub(crate) use ob_prlist::{Gh, GhReply as Reply};

use ob_prlist::Bots;
use std::path::Path;
use std::time::Duration;

use ob_cli::Env;
use ob_forge::{CiRuns, RunIds};
use ob_gh::{CliError, GhCall, GhProcess, GhRunner as _};
use ob_ids::RepoSlug;
use ob_refresh::worklist_board::js_trim;
use ob_refresh::worklist_values::Values;
use serde_json::Value;

use crate::pr_arm;
use crate::pr_automerge::{self, Candidate, GitCheckout};
use crate::ship_block::{self, GitTree, PR_FIELDS, ReadError, Reads, Tree};
use crate::{Exit, Io, Server};
use ob_proto::state::State;

/// How long one `gh` call may run.
pub(crate) const LIMIT: Duration = Duration::from_mins(15);
const SETTINGS_TTL_MS: i64 = 60 * 60_000;
const ACTIONS: [&str; 11] = [
    "merge",
    "ready",
    "draft",
    "update",
    "rerun",
    "auto",
    "no-auto",
    "automerge",
    "ready-green",
    "arm",
    "disarm",
];
const USAGE: &str = "usage: overbridge prs act <merge|ready|draft|update|rerun|auto|no-auto> <owner/repo#n> [--head <sha>]";
/// Most layers one stack walk follows.
const STACK_LIMIT: usize = 64;
/// Most open PRs one stack lookup reads; a full page may have cut a layer off.
const LIST_LIMIT: usize = 200;

/// The `gh` binary, time-limited.
#[derive(Debug, Clone, Copy)]
pub(crate) struct GhProc<'cwd> {
    pub cwd: &'cwd Path,
    pub limit: Duration,
}

impl Gh for GhProc<'_> {
    fn run(&self, args: &[String]) -> Reply {
        let reply = |code: i32, stdout: &str, stderr: &str| Reply {
            code,
            stdout: js_trim(stdout).to_owned(),
            stderr: js_trim(stderr).to_owned(),
        };
        let call = GhCall::new(args, self.limit).in_dir(self.cwd);

        match GhProcess::default().run(&call) {
            Ok(out) => reply(0, &out.stdout, &out.stderr),
            Err(fault @ CliError::TimedOut(_)) => reply(124, "", &fault.to_string()),
            Err(CliError::Spawn(_)) => reply(127, "", "gh could not start"),
            Err(CliError::NoPullRequest(exit) | CliError::Failed(exit)) => {
                reply(exit.code.unwrap_or(1), &exit.stdout, &exit.stderr)
            }
        }
    }
}

const fn ok(reply: &Reply) -> bool {
    reply.code == 0
}

/// The first error line, else the first output line, else the exit code.
fn failure(reply: &Reply) -> String {
    let first = |text: &str| text.split('\n').next().unwrap_or_default().to_owned();
    let line = first(&reply.stderr);

    if !line.is_empty() {
        return line;
    }
    let line = first(&reply.stdout);

    if line.is_empty() {
        format!("exit {}", reply.code)
    } else {
        line
    }
}

/// `owner/name#n` as its parts. A number past 15 digits is not read (JavaScript would round it).
fn parse_ref(text: &str) -> Option<(&str, u64)> {
    let (repo, digits) = text.split_once('#')?;

    if repo.parse::<RepoSlug>().is_err()
        || digits.is_empty()
        || digits.len() > 15
        || !digits.bytes().all(|byte| byte.is_ascii_digit())
    {
        return None;
    }

    digits.parse().ok().map(|number| (repo, number))
}

/// The text says a merge method is not allowed or disabled.
fn method_refused(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();

    if lower.contains("not allowed") {
        return true;
    }

    lower
        .split(['\n', '\r', '\u{2028}', '\u{2029}'])
        .any(|line| {
            ["merge commit", "squash", "rebase"]
                .iter()
                .filter_map(|word| line.find(word).map(|at| at.saturating_add(word.len())))
                .min()
                .and_then(|end| line.get(end..))
                .is_some_and(|rest| rest.contains("disabled"))
        })
}

fn truthy(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null) => false,
        Some(Value::Bool(flag)) => *flag,
        Some(Value::Number(count)) => count.as_f64().is_some_and(|num| num != 0.0),
        Some(Value::String(text)) => !text.is_empty(),
        Some(_) => true,
    }
}

/// The first method the repo allows.
fn merge_flag(settings: Option<String>) -> Option<&'static str> {
    let parsed: Value = serde_json::from_str(&settings?).ok()?;
    let Value::Object(allowed) = parsed else {
        return None;
    };

    [
        ("squashMergeAllowed", "--squash"),
        ("mergeCommitAllowed", "--merge"),
        ("rebaseMergeAllowed", "--rebase"),
    ]
    .into_iter()
    .find(|(key, _)| truthy(allowed.get(*key)))
    .map(|(_, flag)| flag)
}

/// Open PRs of one stack in `gh pr list`'s reply, bottom first, as (number, head commit).
///
/// A parent is the one PR whose head branch is the base; a child the one PR based on the head. Fork PRs never
/// link (their branch is another repo's). Fewer than two when `number` is in no stack.
fn layers_in(text: &str, number: u64, default: Option<&str>) -> Vec<(u64, String)> {
    struct Found<'text> {
        number: u64,
        base: &'text str,
        head: &'text str,
        sha: &'text str,
    }
    let Ok(Value::Array(items)) = serde_json::from_str::<Value>(text) else {
        return Vec::new();
    };
    let prs: Vec<Found<'_>> = items
        .iter()
        .filter(|item| !truthy(item.get("isCrossRepository")))
        .filter_map(|item| {
            Some(Found {
                number: item.get("number")?.as_u64()?,
                base: item.get("baseRefName")?.as_str()?,
                head: item.get("headRefName")?.as_str()?,
                sha: item.get("headRefOid").and_then(Value::as_str).unwrap_or(""),
            })
        })
        .collect();
    let Some(own) = prs.iter().find(|pr| pr.number == number) else {
        return Vec::new();
    };
    let mut chain: std::collections::VecDeque<&Found<'_>> = std::collections::VecDeque::from([own]);

    for _ in 0..STACK_LIMIT {
        let Some(bottom) = chain.front().copied() else {
            break;
        };
        let (base, own_number) = (&bottom.base, bottom.number);

        if default == Some(*base) {
            break;
        }
        let mut parents = prs
            .iter()
            .filter(|pr| pr.number != own_number && pr.head == *base);

        match (parents.next(), parents.next()) {
            (Some(parent), None) if !chain.iter().any(|seen| seen.number == parent.number) => {
                chain.push_front(parent);
            }
            _ => break,
        }
    }

    for _ in 0..STACK_LIMIT {
        let Some(top) = chain.back().copied() else {
            break;
        };
        let (head, own_number) = (&top.head, top.number);

        if default == Some(*head) {
            break;
        }
        let mut children = prs
            .iter()
            .filter(|pr| pr.number != own_number && pr.base == *head);

        match (children.next(), children.next()) {
            (Some(child), None) if !chain.iter().any(|seen| seen.number == child.number) => {
                chain.push_back(child);
            }
            _ => break,
        }
    }

    chain
        .iter()
        .map(|pr| (pr.number, pr.sha.to_owned()))
        .collect()
}

/// What a PR's base branch is to it.
enum Parent {
    Live,
    /// Its own PR merged it into the default branch, and nothing moved it since.
    Finished,
    Doubtful,
}

struct Target<'run> {
    repo: &'run str,
    number: u64,
    head: Option<&'run str>,
}

struct Act<'run> {
    bots: Bots,
    gh: &'run dyn Gh,
    values: Values,
    now_ms: i64,
    /// The root whose findings and ship blockers hold a PR back; none before the next major release.
    findings_root: Option<std::path::PathBuf>,
    tree: &'run dyn Tree,
    runs: CiRuns,
}

impl Act<'_> {
    fn pr(&self, target: &Target<'_>, args: &[&str]) -> Reply {
        let mut words: Vec<String> = vec!["pr".to_owned()];

        words.extend(args.iter().map(|word| (*word).to_owned()));
        words.extend(["-R".to_owned(), target.repo.to_owned()]);
        self.gh.run(&words)
    }

    /// Why `target` may not ship yet: its findings, review feedback, base or checks. What cannot be read holds
    /// it back.
    fn held(&self, target: &Target<'_>) -> Option<String> {
        let root = self.findings_root.as_deref()?;
        let (pr, branch) = match self.shipping(target, PR_FIELDS) {
            Ok(read) => read,
            Err(why) => return Some(format!("could not read it to check what blocks it: {why}")),
        };

        Self::findings(root, target, &branch)
            .unwrap_or_else(Some)
            .or_else(|| self.blocked(root, target.repo, &pr))
    }

    /// The PR's `gh pr view --json` of `fields` and its head branch, or why they were not read.
    fn shipping(&self, target: &Target<'_>, fields: &str) -> Result<(Value, String), String> {
        let number = target.number.to_string();
        let reply = self.pr(target, &["view", &number, "--json", fields]);

        serde_json::from_str::<Value>(&reply.stdout)
            .ok()
            .filter(|_| ok(&reply))
            .and_then(|pr| {
                let branch = pr.get("headRefName")?.as_str()?.to_owned();

                Some((pr, branch))
            })
            .ok_or_else(|| failure(&reply))
    }

    /// The refusal for undecided findings, or why they were not read.
    fn findings(root: &Path, target: &Target<'_>, branch: &str) -> Result<Option<String>, String> {
        // a finding names the repo as registered or as GitHub does
        let registered: Vec<String> = ob_config::registry(root)
            .into_iter()
            .filter(|(_, slug)| slug.eq_ignore_ascii_case(target.repo))
            .map(|(name, _)| name)
            .collect();
        let names: Vec<&str> = registered
            .iter()
            .map(String::as_str)
            .chain(target.repo.rsplit('/').next())
            .collect();
        let meta = root.join(".overbridge");

        ob_findings::undecided_anywhere(&meta, &names, branch, Some(target.number))
            .map(|held| ob_findings::refusal(branch, &held))
            .map_err(|fault| fault.to_string())
    }

    /// Why the word of `gh` or origin on `pr` holds it back.
    fn blocked(&self, root: &Path, repo: &str, pr: &Value) -> Option<String> {
        ship_block::blocked(&self.blockers(root, repo, pr, ship_block::pr_blockers))
    }

    /// `read` over this action's `gh`, `git` and clone.
    fn blockers(
        &self,
        root: &Path,
        repo: &str,
        pr: &Value,
        read: fn(Reads<'_>, Option<&ship_block::At>, &Value) -> Vec<String>,
    ) -> Vec<String> {
        let gh = |args: &[&str]| {
            let words: Vec<String> = args.iter().map(|word| (*word).to_owned()).collect();
            let reply = self.gh.run(&words);

            if ok(&reply) {
                Ok(reply.stdout)
            } else {
                Err(ReadError::Gh(failure(&reply)))
            }
        };
        let at = ship_block::locate(self.tree, root, None, repo);
        let reads = Reads {
            bots: self.bots,
            gh: &gh,
            tree: self.tree,
            repo,
        };

        read(reads, at.as_ref(), pr)
    }

    /// Turns auto-merge off on a PR something now blocks. Only a blocker that was read counts: a failed read
    /// leaves auto-merge on, since nothing turns it on again.
    fn disarm(&self, target: &Target<'_>) -> String {
        let number = target.number;
        let held = |why: &str| format!("PR #{number}: held: {why}");
        let Some(root) = self.findings_root.as_deref() else {
            return held(
                "auto-merge is only checked when it is armed before the next major release",
            );
        };
        let fields = format!("{PR_FIELDS},autoMergeRequest");
        let (pr, branch) = match self.shipping(target, &fields) {
            Ok(read) => read,
            Err(why) => return held(&format!("could not read it: {why}")),
        };
        if !pr.get("autoMergeRequest").is_some_and(Value::is_object) {
            return held("auto-merge is off");
        }
        let (found, unread) = match Self::findings(root, target, &branch) {
            Ok(found) => (found, None),
            Err(why) => (None, Some(why)),
        };
        let blockers: Vec<String> = found
            .into_iter()
            .chain(self.blockers(root, target.repo, &pr, ship_block::found_blockers))
            .collect();
        if blockers.is_empty() {
            return held(unread.as_deref().unwrap_or("nothing read blocks it"));
        }
        let said = self.auto(target, false);

        format!("{said}, since {}", blockers.join("; "))
    }

    fn settings_key(target: &Target<'_>) -> String {
        format!("gh:repo:{}:settings", target.repo)
    }

    /// The repo's merge methods and default branch, held up to `ttl_ms`.
    fn settings(&self, target: &Target<'_>, ttl_ms: i64) -> Option<String> {
        let read = || {
            let info = self.gh.run(&[
                "repo".to_owned(),
                "view".to_owned(),
                target.repo.to_owned(),
                "--json".to_owned(),
                "squashMergeAllowed,mergeCommitAllowed,rebaseMergeAllowed,defaultBranchRef"
                    .to_owned(),
            ]);

            ok(&info).then_some(info.stdout)
        };

        self.values
            .cached(&Self::settings_key(target), ttl_ms, self.now_ms, read)
    }

    fn default_branch(&self, target: &Target<'_>) -> Option<String> {
        self.settings(target, SETTINGS_TTL_MS)
            .and_then(|text| serde_json::from_str::<Value>(&text).ok())
            .and_then(|info| {
                info.pointer("/defaultBranchRef/name")?
                    .as_str()
                    .map(str::to_owned)
            })
    }

    /// Whether `branch` is a finished parent. One that no PR, or many, merged from lives on.
    fn parent(&self, target: &Target<'_>, branch: &str, default: &str) -> Result<Parent, String> {
        let reply = self.pr(
            target,
            &[
                "list",
                "--head",
                branch,
                "--state",
                "merged",
                "--json",
                "baseRefName,headRefOid,isCrossRepository",
                "--limit",
                "10",
            ],
        );

        if !ok(&reply) {
            return Err(failure(&reply));
        }
        let found: Vec<Value> =
            serde_json::from_str(&reply.stdout).map_err(|fault| fault.to_string())?;
        let ours: Vec<&Value> = found
            .iter()
            .filter(|pr| !truthy(pr.get("isCrossRepository")))
            .collect();
        let [merged] = ours.as_slice() else {
            return Ok(Parent::Live);
        };
        let tip = self.gh.run(&[
            "api".to_owned(),
            format!("repos/{}/git/ref/heads/{branch}", target.repo),
        ]);

        if !ok(&tip) {
            return Err(failure(&tip));
        }
        let tip = serde_json::from_str::<Value>(&tip.stdout).map_err(|fault| fault.to_string())?;
        let unmoved = tip.pointer("/object/sha") == merged.get("headRefOid");
        let into_default = merged.get("baseRefName").and_then(Value::as_str) == Some(default);

        Ok(if unmoved && into_default {
            Parent::Finished
        } else {
            Parent::Doubtful
        })
    }

    /// Move `number` to the default branch when its base has already merged, as merging it there would strand
    /// it. None when it may merge where it is.
    fn rescue(&self, target: &Target<'_>, list: &str, number: u64) -> Option<String> {
        let open: Vec<Value> = serde_json::from_str(list).ok()?;
        let word = |pr: &Value, key: &str| pr.get(key).and_then(Value::as_str).map(str::to_owned);
        let base = open
            .iter()
            .find(|pr| pr.get("number").and_then(Value::as_u64) == Some(number))
            .and_then(|pr| word(pr, "baseRefName"))?;
        let parent_open = open.iter().any(|pr| {
            !truthy(pr.get("isCrossRepository")) && word(pr, "headRefName").as_ref() == Some(&base)
        });

        if parent_open {
            return None;
        }
        let default = self.default_branch(target);
        let Some(default) = default else {
            return Some(format!("PR #{number}: could not read the default branch"));
        };

        if base == default {
            return None;
        }

        match self.parent(target, &base, &default) {
            Ok(Parent::Live) => None,
            Ok(Parent::Doubtful) => Some(format!(
                "PR #{number}: a PR already merged from its base `{base}`, so merging there may strand it. Change its base, or merge it on GitHub"
            )),
            Err(why) => Some(format!(
                "PR #{number}: could not tell whether `{base}` already merged: {why}"
            )),
            Ok(Parent::Finished) => {
                let reply = self.pr(target, &["edit", &number.to_string(), "--base", &default]);

                Some(if ok(&reply) {
                    format!(
                        "PR #{number}: its base `{base}` already merged, so it now targets {default}. Refresh, then merge again"
                    )
                } else {
                    format!(
                        "PR #{number}: its base `{base}` already merged, and it could not be moved to {default}: {}",
                        failure(&reply)
                    )
                })
            }
        }
    }

    /// `gh pr merge` with the method the repo allows; the first error line, none on success.
    fn merge_call(&self, target: &Target<'_>, extra: &[&str]) -> Option<String> {
        if let Some(why) = self.held(target) {
            return Some(why);
        }
        let flag = merge_flag(self.settings(target, SETTINGS_TTL_MS));
        let Some(flag) = flag else {
            return Some("could not tell which merge method the repo allows".to_owned());
        };
        let number = target.number.to_string();
        let merge = |method: &str| {
            let mut args = vec!["merge", number.as_str(), method];

            if let Some(head) = target.head {
                args.extend(["--match-head-commit", head]);
            }
            args.extend(extra);
            self.pr(target, &args)
        };
        let mut reply = merge(flag);

        if !ok(&reply) && method_refused(&format!("{}{}", reply.stderr, reply.stdout)) {
            let fresh = merge_flag(self.settings(target, 0));

            if let Some(other) = fresh.filter(|other| *other != flag) {
                reply = merge(other);
            }
        }

        (!ok(&reply)).then(|| failure(&reply))
    }

    fn merge(&self, target: &Target<'_>) -> String {
        self.merge_call(target, &[]).map_or_else(
            || format!("merged PR #{}", target.number),
            |why| format!("PR #{}: {why}", target.number),
        )
    }

    /// Arms one PR of a repo with `agent.auto-merge` on.
    fn arm(&self, env: &Env, candidate: &Candidate<'_>) -> String {
        let number = candidate.number;

        let opted = || {
            ob_config::auto_merge_slugs(&env.root, env.vocabulary)
                .contains(&candidate.repo.to_ascii_lowercase())
        };
        let allowed = auto_merge_override(env, candidate)
            .is_ok_and(|overridden| overridden.unwrap_or_else(opted));
        if !allowed {
            return format!("PR #{number}: held: agent.auto-merge is off for this repo");
        }
        let target = Target {
            repo: candidate.repo,
            number,
            head: None,
        };
        if let Some(why) = self.held(&target) {
            return format!("PR #{number}: held: {why}");
        }
        match pr_arm::arm(self.gh, &GitCheckout, candidate, &self.values, self.now_ms) {
            Ok(()) => format!("PR #{number}: auto-merge on"),
            Err(why) => format!("PR #{number}: {why}"),
        }
    }

    fn auto(&self, target: &Target<'_>, on: bool) -> String {
        let number = target.number;

        if on {
            return self.merge_call(target, &["--auto"]).map_or_else(
                || format!("PR #{number}: auto-merge on"),
                |why| format!("PR #{number}: {why}"),
            );
        }
        let reply = self.pr(target, &["merge", &number.to_string(), "--disable-auto"]);

        if ok(&reply) {
            format!("PR #{number}: auto-merge off")
        } else {
            format!("PR #{number}: {}", failure(&reply))
        }
    }

    fn layers(
        &self,
        action: &str,
        target: &Target<'_>,
        list: &str,
    ) -> Result<Vec<(u64, String)>, String> {
        let layers = layers_in(list, target.number, None);

        // a PR from the default branch, such as a release, is no parent of the PRs into it
        if layers.len() < 2 || !matches!(action, "merge" | "auto") {
            return Ok(layers);
        }
        let Some(default) = self.default_branch(target) else {
            return Err(format!(
                "PR #{}: could not read the default branch",
                target.number
            ));
        };

        Ok(layers_in(list, target.number, Some(&default)))
    }

    /// Arm the merge of the bottom of `layers`, or of `target` when in no stack and it must move first. None
    /// when it is in no stack and may merge where it is.
    fn merge_bottom(
        &self,
        target: &Target<'_>,
        list: &str,
        layers: &[(u64, String)],
    ) -> Option<String> {
        let (bottom, sha) = layers
            .first()
            .map_or((target.number, ""), |(number, sha)| (*number, sha.as_str()));
        let above = layers.len().saturating_sub(1);

        if let Some(said) = self.rescue(target, list, bottom) {
            return Some(said);
        }
        if above == 0 {
            return None;
        }
        let layer = Target {
            repo: target.repo,
            number: bottom,
            head: if bottom == target.number {
                target.head
            } else {
                Some(sha).filter(|word| !word.is_empty())
            },
        };
        let said = self.auto(&layer, true);

        Some(if succeeded(&said) {
            format!(
                "{said}. The {above} above it in the stack wait: merge each once it targets the default branch"
            )
        } else {
            said
        })
    }

    /// `ready` and `no-auto` on a stacked PR act on every layer, bottom first, stopping at the first failure.
    /// `merge` and `auto` act on the bottom layer alone: a layer above merged now would land in its parent's
    /// branch and never reach the default one. None when in no stack and free to merge where it is.
    fn stack(&self, action: &str, target: &Target<'_>) -> Option<String> {
        let list = self.pr(
            target,
            &[
                "list",
                "--state",
                "open",
                "--json",
                "number,baseRefName,headRefName,headRefOid,isCrossRepository",
                "--limit",
                "200",
            ],
        );

        if !ok(&list) {
            return Some(format!(
                "PR #{}: could not read the open PRs to find its stack: {}",
                target.number,
                failure(&list)
            ));
        }

        if serde_json::from_str::<Vec<Value>>(&list.stdout).is_ok_and(|all| all.len() >= LIST_LIMIT)
        {
            return Some(format!(
                "PR #{}: too many open PRs to find its stack",
                target.number
            ));
        }
        let layers = match self.layers(action, target, &list.stdout) {
            Ok(layers) => layers,
            Err(why) => return Some(why),
        };
        let total = layers.len();

        if matches!(action, "merge" | "auto") {
            return self.merge_bottom(target, &list.stdout, &layers);
        }
        if total < 2 {
            return None;
        }

        for (at, (number, sha)) in layers.iter().enumerate() {
            let layer = Target {
                repo: target.repo,
                number: *number,
                head: if *number == target.number {
                    target.head
                } else {
                    Some(sha.as_str()).filter(|word| !word.is_empty())
                },
            };
            let said = match action {
                "ready" => self.ready(&layer),
                _ => self.auto(&layer, false),
            };

            if !succeeded(&said) {
                return Some(format!(
                    "{said} (layer {} of {total}, {at} before it done)",
                    at.saturating_add(1)
                ));
            }
        }

        Some(match action {
            "ready" => format!("{total} PRs ready for review"),
            _ => format!("{total} PRs auto-merge off"),
        })
    }

    fn ready(&self, target: &Target<'_>) -> String {
        let number = target.number;
        if let Some(why) = self.held(target) {
            return format!("PR #{number}: {why}");
        }
        let reply = self.pr(target, &["ready", &number.to_string()]);

        if ok(&reply) {
            format!("PR #{number} ready for review")
        } else {
            format!("PR #{number}: {}", failure(&reply))
        }
    }

    fn draft(&self, target: &Target<'_>) -> String {
        let number = target.number;
        let reply = self.pr(target, &["ready", &number.to_string(), "--undo"]);

        if ok(&reply) {
            format!("PR #{number} back to draft")
        } else {
            format!("PR #{number}: {}", failure(&reply))
        }
    }

    fn update(&self, target: &Target<'_>) -> String {
        let number = target.number;
        let reply = self.pr(target, &["update-branch", &number.to_string()]);

        if ok(&reply) {
            format!("PR #{number}: branch updated")
        } else {
            format!("PR #{number}: {}", failure(&reply))
        }
    }

    fn rerun(&self, target: &Target<'_>, sha: &str) -> String {
        let number = target.number;
        let list = self.gh.run(&(self.runs.commit_runs)(target.repo, sha));

        if !ok(&list) {
            return format!("PR #{number}: {}", failure(&list));
        }
        let Some(ids) = (self.runs.failed_runs)(&list.stdout) else {
            return format!("PR #{number}: could not read the workflow runs");
        };

        if ids.is_empty() {
            return format!("PR #{number}: no failed workflow run to rerun");
        }

        for id in &ids {
            let mut words = (self.runs.rerun)(&RunIds {
                run: id.clone(),
                job: None,
            });

            words.extend(["-R".to_owned(), target.repo.to_owned()]);
            let reply = self.gh.run(&words);

            if !ok(&reply) {
                return format!("PR #{number}: {}", failure(&reply));
            }
        }

        let count = ids.len();

        format!(
            "PR #{number}: rerunning {count} failed run{}",
            if count == 1 { "" } else { "s" }
        )
    }
}

fn digits_then(text: &str) -> Option<&str> {
    let end = text
        .find(|ch: char| !ch.is_ascii_digit())
        .unwrap_or(text.len());

    (end > 0).then(|| text.get(end..)).flatten()
}

/// What the workspaces on `candidate` override `agent.auto-merge` to; off wins. The caller's own workspace says
/// nothing about another's PR.
fn auto_merge_override(env: &Env, candidate: &Candidate<'_>) -> Result<Option<bool>, String> {
    let Some(state) = crate::state::load(&env.meta()).map_err(|why| why.to_string())? else {
        return Ok(None);
    };
    let state: State = serde_json::from_value(state).map_err(|why| why.to_string())?;
    let folders: Vec<String> = ob_config::registry(&env.root)
        .into_iter()
        .filter(|(_, slug)| slug.eq_ignore_ascii_case(candidate.repo))
        .map(|(folder, _)| folder)
        .collect();
    let claimed = state.workspaces.iter().filter(|(_, workspace)| {
        folders.iter().any(|folder| {
            workspace
                .repos
                .get(folder)
                .is_some_and(|claim| claim.pr == Some(candidate.number))
        })
    });
    let watched = state.watching.iter().flatten().filter(|(_, entry)| {
        entry.pr == candidate.number && entry.slug.eq_ignore_ascii_case(candidate.repo)
    });
    let worktree = candidate
        .worktree
        .as_deref()
        .and_then(|dir| dir.parent()?.file_name()?.to_str());

    Ok(claimed
        .map(|(name, _)| name.as_str())
        .chain(watched.map(|(_, entry)| entry.ws.as_str()))
        .chain(worktree)
        .filter_map(|name| {
            state
                .workspaces
                .get(name)?
                .overrides
                .get(ob_config::AUTO_MERGE)?
                .as_bool()
        })
        .reduce(|held, next| held && next))
}

/// Whether a message reports success.
fn succeeded(message: &str) -> bool {
    if message.starts_with("merged") {
        return true;
    }

    if let Some(rest) = message.strip_prefix("PR #").and_then(digits_then) {
        if let Some(tail) = rest.strip_prefix(' ') {
            return tail.starts_with("ready for review") || tail.starts_with("back to draft");
        }

        if let Some(tail) = rest.strip_prefix(": ") {
            return tail.starts_with("branch updated")
                || tail.starts_with("auto-merge on")
                || tail.starts_with("auto-merge off")
                || tail
                    .strip_prefix("rerunning ")
                    .and_then(digits_then)
                    .is_some();
        }
    }

    digits_then(message).is_some_and(|rest| {
        [" PRs ready for review", " PRs auto-merge off"]
            .iter()
            .any(|tail| rest.starts_with(tail))
    })
}

/// `prs act`: `args` are the words after `act`.
pub(crate) fn run(
    (env, bots): (&Env, Bots),
    gh: &dyn Gh,
    (server, runs): (&dyn Server, CiRuns),
    args: &[&str],
    io: &mut Io<'_>,
) -> Exit {
    let message = act((env, bots), gh, runs, args, io.now_ms);

    // the server's cache is stale after any action that reached `gh`; a stack action also writes other layers
    if let (Ok(_), Some((repo, number))) = (&message, args.get(1).and_then(|word| parse_ref(word)))
    {
        for path in [
            format!("/gh/invalidate?repo={repo}&numbers={number}"),
            format!("/gh/invalidate?repo={repo}"),
        ] {
            drop(server.post(&path, ""));
        }
    }

    let (code, line) = match message {
        Ok(text) if succeeded(&text) => (0, text),
        Ok(text) => (1, format!("overbridge: {text}")),
        Err(refusal) => (1, format!("overbridge: {refusal}")),
    };

    match writeln!(io.err, "{line}") {
        Ok(()) | Err(_) => Exit::Code(code),
    }
}

/// Why `prs act` did not run.
#[derive(Debug, thiserror::Error)]
enum ActError {
    #[error("{USAGE}")]
    Usage,
    #[error("not a PR reference: {0}")]
    NotRef(String),
}

/// A merge of a PR, or of the workspace whose worktree it ships from, waits for the drafted comments.
fn drafted(env: &Env, action: &str, (repo, number): (&str, u64), worktree: Option<&Path>) -> bool {
    let meta = env.meta();
    let own = worktree.and_then(|dir| dir.parent()?.file_name()?.to_str());

    matches!(action, "merge" | "auto" | "automerge" | "arm")
        && (ob_fs::has_pr_draft(&meta, repo, number)
            || own.is_some_and(|ws| ob_fs::has_workspace_draft(&meta, ws)))
}

fn act(
    (env, bots): (&Env, Bots),
    gh: &dyn Gh,
    runs: CiRuns,
    args: &[&str],
    now_ms: u64,
) -> Result<String, ActError> {
    let (Some(action), Some(reference)) = (args.first(), args.get(1)) else {
        return Err(ActError::Usage);
    };
    let flag = args.get(2).copied();

    let worktree = match args.get(4..) {
        Some(["--worktree", dir])
            if matches!(*action, "automerge" | "ready-green" | "arm" | "disarm") =>
        {
            Some(std::path::PathBuf::from(dir))
        }
        _ => None,
    };

    if !ACTIONS.contains(action) || flag.is_some_and(|word| word != "--head") {
        return Err(ActError::Usage);
    }
    let Some((repo, number)) = parse_ref(reference) else {
        return Err(ActError::NotRef((*reference).to_owned()));
    };
    let sha = args.get(3).copied().filter(|word| !word.is_empty());
    let target = Target {
        repo,
        number,
        head: sha,
    };

    if matches!(
        *action,
        "merge" | "auto" | "automerge" | "ready-green" | "arm"
    ) && sha.is_none()
    {
        return Ok(format!("PR #{number}: no head commit known. Refresh first"));
    }
    if drafted(env, action, (repo, number), worktree.as_deref()) {
        return Ok(format!("PR #{number}: held: {}", ob_fs::DRAFT_HOLD));
    }
    let run = Act {
        bots,
        gh,
        values: Values::new(&env.meta()),
        now_ms: i64::try_from(now_ms).unwrap_or(i64::MAX),
        findings_root: ob_proc::next_major().then(|| env.root.clone()),
        tree: &GitTree,
        runs,
    };

    if matches!(*action, "merge" | "ready" | "auto" | "no-auto")
        && let Some(said) = run.stack(action, &target)
    {
        return Ok(said);
    }

    let candidate = Candidate {
        repo,
        number,
        head: sha.unwrap_or_default(),
        worktree,
    };

    if *action == "automerge" {
        return Ok(
            match pr_automerge::hold(run.gh, &GitCheckout, &candidate, &run.values, run.now_ms) {
                Ok(()) => run.merge(&target),
                Err(why) => format!("PR #{number}: held: {why}"),
            },
        );
    }

    if *action == "arm" {
        return Ok(run.arm(env, &candidate));
    }

    if *action == "ready-green" {
        return Ok(
            match pr_automerge::hold_draft(
                run.gh,
                &GitCheckout,
                &candidate,
                &run.values,
                run.now_ms,
            ) {
                Ok(()) => run.ready(&target),
                Err(why) => format!("PR #{number}: held: {why}"),
            },
        );
    }

    Ok(match *action {
        "merge" => run.merge(&target),
        "ready" => run.ready(&target),
        "draft" => run.draft(&target),
        "update" => run.update(&target),
        "rerun" => sha.map_or_else(
            || format!("PR #{number}: no head commit known. Refresh first"),
            |head| run.rerun(&target, head),
        ),
        "auto" => run.auto(&target, true),
        "disarm" if auto_merge_override(env, &candidate) == Ok(Some(false)) => {
            run.auto(&target, false)
        }
        "disarm" => run.disarm(&target),
        _ => run.auto(&target, false),
    })
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use pretty_assertions::assert_eq;

    use super::*;
    use ob_provider_github_actions_run::CI;

    /// Replays the scripted replies in order and keeps the calls, as a fake `gh`.
    struct Script {
        replies: Vec<Reply>,
        calls: RefCell<Vec<Vec<String>>>,
    }

    impl Gh for Script {
        fn run(&self, args: &[String]) -> Reply {
            let seen = self.calls.borrow().len();

            self.calls.borrow_mut().push(args.to_vec());

            self.replies.get(seen).cloned().unwrap_or_else(|| Reply {
                code: 99,
                stdout: String::new(),
                stderr: "no reply scripted".to_owned(),
            })
        }
    }

    fn pr_json(number: u64, base: &str, head: &str, fork: bool) -> Value {
        serde_json::json!({
            "number": number,
            "baseRefName": base,
            "headRefName": head,
            "headRefOid": format!("s{number}"),
            "isCrossRepository": fork,
        })
    }

    #[rstest::rstest]
    #[case::chain(&[(1, "main", "a", false), (2, "a", "b", false), (3, "b", "c", false)], 2, &[1, 2, 3])]
    #[case::lone_pr(&[(1, "main", "a", false), (2, "main", "b", false)], 1, &[1])]
    #[case::two_parents(&[(1, "x", "a", false), (2, "x", "a", false), (3, "a", "b", false)], 3, &[3])]
    #[case::two_children(&[(1, "main", "a", false), (2, "a", "b", false), (3, "a", "c", false)], 1, &[1])]
    #[case::cycle(&[(1, "b", "a", false), (2, "a", "b", false)], 1, &[2, 1])]
    #[case::fork_named_like_the_base(&[(1, "main", "a", false), (2, "z", "main", true)], 1, &[1])]
    #[case::unlisted(&[(1, "main", "a", false)], 9, &[])]
    fn layers_follow_one_unambiguous_chain(
        #[case] prs: &[(u64, &str, &str, bool)],
        #[case] pressed: u64,
        #[case] want: &[u64],
    ) {
        let list = Value::Array(
            prs.iter()
                .map(|(number, base, head, fork)| pr_json(*number, base, head, *fork))
                .collect(),
        );
        let got: Vec<u64> = layers_in(&list.to_string(), pressed, None)
            .into_iter()
            .map(|(number, _)| number)
            .collect();

        assert_eq!(got, want);
    }

    #[rstest::rstest]
    #[case::claimed(None, Some(true))]
    #[case::off_wins(Some("w2"), Some(false))]
    fn an_arm_reads_the_override_of_the_workspaces_on_the_pr(
        #[case] other: Option<&str>,
        #[case] want: Option<bool>,
    ) {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join(".overbridge")).unwrap();
        let holding = |on: bool| {
            serde_json::json!({
                "repos": { "app": { "branch": "feat/a", "pr": 7 } },
                "overrides": { "agent.auto-merge": on }
            })
        };
        let mut state = serde_json::json!({ "version": 1, "workspaces": { "w1": holding(true) } });
        if let Some(name) = other {
            state["workspaces"][name] = holding(false);
            state["watching"] = serde_json::json!({ "me/app#7": {
                "repo": "app", "slug": "me/app", "branch": "feat/a", "pr": 7, "ws": name,
                "since": "x", "noticedAt": "x"
            } });
        }
        std::fs::write(dir.path().join(".overbridge/state.json"), state.to_string()).unwrap();
        let env = Env {
            root: dir.path().to_path_buf(),
            cwd: dir.path().to_path_buf(),
            name: None,
            vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
        };
        let candidate = Candidate {
            repo: "me/app",
            number: 7,
            head: "abc",
            worktree: Some(dir.path().join("w1/app")),
        };

        assert_eq!(auto_merge_override(&env, &candidate), Ok(want));
    }

    #[test]
    fn a_disarm_reads_the_override_through_the_worktree_it_is_given() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join(".overbridge")).unwrap();
        let state = serde_json::json!({ "version": 1, "workspaces": { "w1": {
            "repos": { "app": { "branch": "feat/a" } },
            "overrides": { "agent.auto-merge": false }
        } } });
        std::fs::write(dir.path().join(".overbridge/state.json"), state.to_string()).unwrap();
        let env = Env {
            root: dir.path().to_path_buf(),
            cwd: dir.path().to_path_buf(),
            name: None,
            vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
        };
        let script = Script {
            replies: vec![Reply {
                code: 0,
                stdout: String::new(),
                stderr: String::new(),
            }],
            calls: RefCell::new(Vec::new()),
        };
        let worktree = dir.path().join("w1/app").display().to_string();
        let (mut out, mut err) = (Vec::new(), Vec::new());

        run(
            (&env, crate::testkit_bots::BOTS),
            &script,
            (&crate::NoServer, CI.runs),
            &[
                "disarm",
                "me/app#7",
                "--head",
                "abc",
                "--worktree",
                &worktree,
            ],
            &mut Io {
                now_ms: 1,
                out: &mut out,
                err: &mut err,
            },
        );

        assert_eq!(
            script.calls.into_inner(),
            vec![vec!["pr", "merge", "7", "--disable-auto", "-R", "me/app"]]
        );
    }

    fn text(value: &Value, key: &str) -> String {
        value.get(key).and_then(Value::as_str).unwrap().to_owned()
    }

    /// Every case in `tests/prs-act/cases.json`.
    #[test]
    fn says_and_calls_what_typescript_does() {
        let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/prs-act/cases.json");
        let cases: Vec<Value> =
            serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap();
        assert_eq!(cases.len(), 29);

        for case in cases {
            let name = text(&case, "name");
            let args: Vec<String> = case["args"]
                .as_array()
                .unwrap()
                .iter()
                .map(|word| word.as_str().unwrap().to_owned())
                .collect();
            let words: Vec<&str> = args.iter().map(String::as_str).collect();
            let replies = case["replies"]
                .as_array()
                .unwrap()
                .iter()
                .map(|reply| Reply {
                    code: i32::try_from(reply["code"].as_i64().unwrap()).unwrap(),
                    stdout: text(reply, "stdout"),
                    stderr: text(reply, "stderr"),
                })
                .collect();
            let script = Script {
                replies,
                calls: RefCell::new(Vec::new()),
            };
            let dir = tempfile::tempdir().unwrap();
            let env = Env {
                root: dir.path().to_path_buf(),
                cwd: dir.path().to_path_buf(),
                name: None,
                vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
            };
            let (mut out, mut err) = (Vec::new(), Vec::new());
            let exit = run(
                (&env, crate::testkit_bots::BOTS),
                &script,
                (&crate::NoServer, CI.runs),
                &words,
                &mut Io {
                    now_ms: 1_700_000_000_000,
                    out: &mut out,
                    err: &mut err,
                },
            );
            let want = &case["expected"];

            assert_eq!(
                exit,
                Exit::Code(i32::try_from(want["exit"].as_i64().unwrap()).unwrap()),
                "{name}"
            );
            assert_eq!(
                String::from_utf8(err).unwrap(),
                text(want, "stderr"),
                "{name}"
            );
            assert_eq!(
                String::from_utf8(out).unwrap(),
                text(want, "stdout"),
                "{name}"
            );
            let calls: Vec<Vec<String>> = want["calls"]
                .as_array()
                .unwrap()
                .iter()
                .map(|call| {
                    call.as_array()
                        .unwrap()
                        .iter()
                        .map(|word| word.as_str().unwrap().to_owned())
                        .collect()
                })
                .collect();

            assert_eq!(script.calls.into_inner(), calls, "{name}");
        }
    }

    #[test]
    fn draft_undoes_ready_and_says_back_to_draft() {
        let script = Script {
            replies: vec![Reply {
                code: 0,
                stdout: String::new(),
                stderr: String::new(),
            }],
            calls: RefCell::new(Vec::new()),
        };
        let dir = tempfile::tempdir().unwrap();
        let env = Env {
            root: dir.path().to_path_buf(),
            cwd: dir.path().to_path_buf(),
            name: None,
            vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
        };
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let exit = run(
            (&env, crate::testkit_bots::BOTS),
            &script,
            (&crate::NoServer, CI.runs),
            &["draft", "o/r#7"],
            &mut Io {
                now_ms: 1,
                out: &mut out,
                err: &mut err,
            },
        );

        assert_eq!(exit, Exit::Code(0));
        assert_eq!(String::from_utf8(err).unwrap(), "PR #7 back to draft\n");
        assert_eq!(
            script.calls.into_inner(),
            vec![vec!["pr", "ready", "7", "--undo", "-R", "o/r"]]
        );
    }

    /// Keeps the paths posted to it.
    struct Posts(std::sync::Mutex<Vec<String>>);

    impl Server for Posts {
        fn post(&self, path: &str, _body: &str) -> Option<(u16, String)> {
            self.0.lock().unwrap().push(path.to_owned());
            None
        }
    }

    #[test]
    fn an_action_drops_what_the_server_holds_for_the_repo() {
        let script = Script {
            replies: vec![Reply {
                code: 0,
                stdout: String::new(),
                stderr: String::new(),
            }],
            calls: RefCell::new(Vec::new()),
        };
        let posts = Posts(std::sync::Mutex::new(Vec::new()));
        let dir = tempfile::tempdir().unwrap();
        let env = Env {
            root: dir.path().to_path_buf(),
            cwd: dir.path().to_path_buf(),
            name: None,
            vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
        };
        let (mut out, mut err) = (Vec::new(), Vec::new());

        run(
            (&env, crate::testkit_bots::BOTS),
            &script,
            (&posts, CI.runs),
            &["draft", "o/r#7"],
            &mut Io {
                now_ms: 1,
                out: &mut out,
                err: &mut err,
            },
        );

        assert_eq!(
            posts.0.into_inner().unwrap(),
            vec![
                "/gh/invalidate?repo=o/r&numbers=7",
                "/gh/invalidate?repo=o/r"
            ]
        );
    }

    #[test]
    fn a_merge_is_held_by_a_failing_check_on_its_head() {
        let root = tempfile::tempdir().unwrap();
        let reply = |stdout: &str| Reply {
            code: 0,
            stdout: stdout.to_owned(),
            stderr: String::new(),
        };
        let script = Script {
            replies: vec![
                reply(
                    r#"{"headRefName":"feat","number":7,"state":"OPEN","mergeable":"CONFLICTING","baseRefName":"main","statusCheckRollup":[{"name":"test","status":"COMPLETED","conclusion":"FAILURE"}]}"#,
                ),
                reply(
                    r#"{"data":{"repository":{"pullRequest":{"reviewThreads":{"pageInfo":{"hasNextPage":false},"nodes":[]}}}}}"#,
                ),
            ],
            calls: RefCell::new(Vec::new()),
        };
        let run = Act {
            bots: crate::testkit_bots::BOTS,
            gh: &script,
            runs: CI.runs,
            values: Values::new(&root.path().join(".overbridge")),
            now_ms: 1,
            findings_root: Some(root.path().to_path_buf()),
            tree: &GitTree,
        };

        let said = run.merge(&Target {
            repo: "o/r",
            number: 7,
            head: None,
        });

        assert_eq!(
            said,
            "PR #7: not shipped: conflicts with its base `main`; failing check(s) on the head: test. Fix this first; pushing a fix is allowed"
        );
        assert_eq!(script.calls.into_inner().len(), 2);
    }

    #[rstest::rstest]
    #[case::blocked(
        true,
        r#""CONFLICTING""#,
        r#"{"enabledAt":"x"}"#,
        "PR #7: auto-merge off, since conflicts with its base `main`"
    )]
    #[case::unread_is_left_armed(
        true,
        r#""UNKNOWN""#,
        r#"{"enabledAt":"x"}"#,
        "PR #7: held: nothing read blocks it"
    )]
    #[case::not_armed(true, r#""CONFLICTING""#, "null", "PR #7: held: auto-merge is off")]
    #[case::stable(
        false,
        r#""CONFLICTING""#,
        r#"{"enabledAt":"x"}"#,
        "PR #7: held: auto-merge is only checked when it is armed before the next major release"
    )]
    fn auto_merge_goes_off_only_for_a_blocker_that_was_read(
        #[case] next_major: bool,
        #[case] mergeable: &str,
        #[case] armed: &str,
        #[case] want: &str,
        #[values(r#"{"workspaces":{}}"#, r#"{"workspaces":1}"#)] state: &str,
    ) {
        let root = tempfile::tempdir().unwrap();
        let meta = root.path().join(".overbridge");
        std::fs::create_dir_all(&meta).unwrap();
        std::fs::write(meta.join("state.json"), state).unwrap();
        let reply = |stdout: String| Reply {
            code: 0,
            stdout,
            stderr: String::new(),
        };
        // the thread read fails: its reply names no list
        let script = Script {
            replies: vec![
                reply(format!(
                    r#"{{"headRefName":"feat","number":7,"state":"OPEN","mergeable":{mergeable},"baseRefName":"main","statusCheckRollup":[],"autoMergeRequest":{armed}}}"#
                )),
                reply("{}".to_owned()),
                reply(String::new()),
            ],
            calls: RefCell::new(Vec::new()),
        };
        let run = Act {
            bots: crate::testkit_bots::BOTS,
            gh: &script,
            values: Values::new(&root.path().join(".overbridge")),
            now_ms: 1,
            findings_root: next_major.then(|| root.path().to_path_buf()),
            tree: &GitTree,
            runs: CI.runs,
        };

        let said = run.disarm(&Target {
            repo: "o/r",
            number: 7,
            head: None,
        });

        let unread = want.ends_with("nothing read blocks it") && state.ends_with(":1}");
        let want = if unread {
            "PR #7: held: state.json: workspaces is a number, not a mapping"
        } else {
            want
        };

        assert_eq!(said, want);
    }

    #[rstest::rstest]
    #[case::stable(false, "merged PR #7", 2)]
    #[case::next(true, "PR #7: feat has 1 undecided finding(s):", 1)]
    fn a_merge_is_held_by_a_finding_of_its_head_branch(
        #[case] next_major: bool,
        #[case] want: &str,
        #[case] calls: usize,
    ) {
        let root = tempfile::tempdir().unwrap();
        let findings = root.path().join(".overbridge/findings");
        std::fs::create_dir_all(&findings).unwrap();
        std::fs::write(
            findings.join("gone.jsonl"),
            r#"{"kind":"finding","id":"a1","at":1,"ws":"gone","repo":"r","branch":"feat","file":"a.rs","line":3}"#,
        )
        .unwrap();
        let reply = |stdout: &str| Reply {
            code: 0,
            stdout: stdout.to_owned(),
            stderr: String::new(),
        };
        let script = Script {
            replies: if next_major {
                vec![reply(r#"{"headRefName":"feat"}"#)]
            } else {
                vec![reply(r#"{"squashMergeAllowed":true}"#), reply("")]
            },
            calls: RefCell::new(Vec::new()),
        };
        let run = Act {
            bots: crate::testkit_bots::BOTS,
            gh: &script,
            runs: CI.runs,
            values: Values::new(&root.path().join(".overbridge")),
            now_ms: 1,
            findings_root: next_major.then(|| root.path().to_path_buf()),
            tree: &GitTree,
        };

        let said = run.merge(&Target {
            repo: "o/r",
            number: 7,
            head: None,
        });

        assert_eq!(said.lines().next(), Some(want));
        assert_eq!(script.calls.into_inner().len(), calls);
    }

    #[test]
    fn a_failed_draft_says_why_and_exits_one() {
        let script = Script {
            replies: vec![Reply {
                code: 1,
                stdout: String::new(),
                stderr: "not a draftable PR".to_owned(),
            }],
            calls: RefCell::new(Vec::new()),
        };
        let dir = tempfile::tempdir().unwrap();
        let env = Env {
            root: dir.path().to_path_buf(),
            cwd: dir.path().to_path_buf(),
            name: None,
            vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
        };
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let exit = run(
            (&env, crate::testkit_bots::BOTS),
            &script,
            (&crate::NoServer, CI.runs),
            &["draft", "o/r#7"],
            &mut Io {
                now_ms: 1,
                out: &mut out,
                err: &mut err,
            },
        );

        assert_eq!(exit, Exit::Code(1));
        assert_eq!(
            String::from_utf8(err).unwrap(),
            "overbridge: PR #7: not a draftable PR\n"
        );
    }

    #[test]
    fn a_refused_method_is_read_the_way_the_regex_does() {
        for (text, want) in [
            ("Merge commits are not allowed", true),
            ("Squash merges are disabled for this repo", true),
            ("rebase\nis disabled", false),
            ("disabled squash", false),
            ("checks are failing", false),
        ] {
            assert_eq!(method_refused(text), want, "{text}");
        }
    }

    #[test]
    fn a_reference_is_owner_name_hash_number() {
        assert_eq!(parse_ref("a/b#007"), Some(("a/b", 7)));
        assert_eq!(parse_ref("a/b/c#1"), None);
        assert_eq!(parse_ref("a/..#1"), None);
        assert_eq!(parse_ref("a b/c#1"), None);
        assert_eq!(parse_ref("a/b#1x"), None);
        assert_eq!(parse_ref("a/b#"), None);
    }
}
