//! The real git and forge behind `branches::prune`, and the sweep after `rm`.

use std::collections::HashSet;
use std::io::Write;
use std::path::Path;

use ob_automation::{Log, Note};
use ob_git::RepoSpec;
use ob_refresh::worklist_values::Values;
use serde_json::Value;

use crate::add::read_repos;
use crate::branches::{Cull, Keep, Local, Pr, RepoGit, Report, prune};
use crate::cleanup_rounds::{Limits, Processes, ReadError, Runner};
use crate::cleanup_scan::PrState;
use crate::rm_types::{Claim, Plan};

/// A repo's bare clone, with the branches state says a workspace claims.
pub(crate) struct Real<'real> {
    pub(crate) root: &'real Path,
    pub(crate) spec: &'real RepoSpec,
    pub(crate) claimed: HashSet<String>,
    pub(crate) run: &'real dyn Runner,
    pub(crate) limits: Limits,
}

impl Real<'_> {
    fn git(&self, args: &[&str]) -> Result<String, ReadError> {
        ob_git::bare_git(self.root, &self.spec.name, args, self.limits.git)
            .map_err(|fault| ReadError::new(fault.to_string()))
    }

    fn read_prs(&self, branches: &[&Local]) -> Vec<Pr> {
        let query = format!("query={}", heads_query(branches.len()));
        let heads: Vec<String> = branches
            .iter()
            .enumerate()
            .map(|(at, local)| format!("h{at}={}", local.name))
            .collect();
        let mut cmd = vec![
            "gh",
            "api",
            "graphql",
            "-f",
            &query,
            "-F",
            "owner={owner}",
            "-F",
            "name={repo}",
        ];

        cmd.extend(heads.iter().flat_map(|head| ["-f", head.as_str()]));
        let ran = self
            .run
            .run(&cmd, &ob_git::bare_path(self.root, &self.spec.name));
        let reply: Value = serde_json::from_str(&ran.stdout).unwrap_or_default();

        reply
            .pointer("/data/repository")
            .and_then(Value::as_object)
            .into_iter()
            .flat_map(|fields| fields.values())
            .filter_map(|field| field.get("nodes")?.as_array())
            .flatten()
            .filter_map(pr_of)
            .collect()
    }
}

const HEADS_PER_QUERY: usize = 30;
/// A merged PR stays merged; a closed one can be reopened.
const MERGED_KEPT_MS: i64 = 90 * 24 * 60 * 60_000;
const CLOSED_KEPT_MS: i64 = 24 * 60 * 60_000;

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .and_then(|since| i64::try_from(since.as_millis()).ok())
        .unwrap_or_default()
}

fn kept_key(repo: &str, local: &Local) -> String {
    format!("gh:pr-done:{repo}:{}:{}", local.name, local.tip)
}

fn kept_pr(values: &Values, repo: &str, local: &Local, now: i64) -> Option<Pr> {
    let key = kept_key(repo, local);
    let held = |state, word, ttl| {
        (values.young(&key, ttl, now).as_deref() == Some(word)).then(|| Pr {
            head: local.name.clone(),
            oid: local.tip.clone(),
            state,
        })
    };

    held(PrState::Merged, "merged", MERGED_KEPT_MS)
        .or_else(|| held(PrState::Closed, "closed", CLOSED_KEPT_MS))
}

/// Keeps the finished PR that ended on the branch's tip, unless the branch has an open one.
fn keep_pr(values: &Values, repo: &str, local: &Local, prs: &[Pr], now: i64) {
    let own = || prs.iter().filter(|pr| pr.head == local.name);

    if own().any(|pr| pr.state == PrState::Open) {
        return;
    }
    let word = own()
        .find(|pr| pr.oid == local.tip)
        .and_then(|pr| match pr.state {
            PrState::Merged => Some("merged"),
            PrState::Closed => Some("closed"),
            PrState::Open => None,
        });

    if let Some(word) = word {
        values.store(&kept_key(repo, local), word, now);
    }
}

/// One query for the PRs of every branch in `branches`, each under its own alias.
fn heads_query(branches: usize) -> String {
    let vars = (0..branches)
        .map(|at| format!(",$h{at}:String!"))
        .collect::<Vec<_>>()
        .concat();
    let fields = (0..branches)
        .map(|at| {
            format!(
                "b{at}:pullRequests(headRefName:$h{at},first:30,orderBy:{{field:CREATED_AT,direction:DESC}}){{nodes{{headRefName headRefOid state}}}}"
            )
        })
        .collect::<Vec<_>>()
        .join(" ");

    format!(
        "query($owner:String!,$name:String!{vars}){{repository(owner:$owner,name:$name){{{fields}}}}}"
    )
}

fn pr_of(node: &Value) -> Option<Pr> {
    let text = |key: &str| node.get(key).and_then(Value::as_str);
    let state = match text("state")? {
        "OPEN" => PrState::Open,
        "MERGED" => PrState::Merged,
        "CLOSED" => PrState::Closed,
        _ => return None,
    };

    Some(Pr {
        head: text("headRefName")?.to_owned(),
        oid: text("headRefOid")?.to_owned(),
        state,
    })
}

impl RepoGit for Real<'_> {
    fn locals(&self) -> Result<Vec<Local>, ReadError> {
        let text = self.git(&[
            "for-each-ref",
            "--format=%(refname:short)%09%(objectname)",
            "refs/heads",
        ])?;

        Ok(text
            .lines()
            .filter_map(|line| line.split_once('\t'))
            .map(|(name, tip)| Local {
                name: name.to_owned(),
                tip: tip.to_owned(),
            })
            .collect())
    }

    fn prs(&self, branches: &[Local], reuse: bool) -> Vec<Pr> {
        let values = Values::new(&self.root.join(".overbridge"));
        let now = now_ms();
        let repo = &self.spec.name;
        let (kept, unread): (Vec<_>, Vec<_>) = branches
            .iter()
            .map(|local| {
                let kept = reuse.then(|| kept_pr(&values, repo, local, now));

                (local, kept.flatten())
            })
            .partition(|(_, kept)| kept.is_some());
        let unread: Vec<&Local> = unread.into_iter().map(|(local, _)| local).collect();
        let read: Vec<Pr> = unread
            .chunks(HEADS_PER_QUERY)
            .flat_map(|chunk| self.read_prs(chunk))
            .collect();

        for local in &unread {
            keep_pr(&values, repo, local, &read, now);
        }

        kept.into_iter()
            .filter_map(|(_, pr)| pr)
            .chain(read)
            .collect()
    }

    fn protected(&self) -> Result<HashSet<String>, ReadError> {
        let mut keep = self.claimed.clone();

        for line in self.git(&["worktree", "list", "--porcelain"])?.lines() {
            if let Some(branch) = line.strip_prefix("branch refs/heads/") {
                keep.insert(branch.to_owned());
            }
        }
        keep.insert(
            ob_git::default_branch(self.root, self.spec, self.limits.git)
                .map_err(|fault| ReadError::new(fault.to_string()))?,
        );
        let seeds: Vec<String> = keep.iter().cloned().collect();

        for seed in seeds {
            keep.extend(ob_stacks::stack_branches(self.root, &self.spec.name, &seed));
        }

        Ok(keep)
    }

    fn unique(&self, branch: &str) -> Option<u32> {
        let tip = format!("refs/heads/{branch}");

        self.git(&["rev-list", "--count", &tip, "--not", "--remotes=origin"])
            .ok()?
            .parse()
            .ok()
    }

    fn delete(&self, local: &Local) -> Result<(), ReadError> {
        let tip = format!("refs/heads/{}", local.name);

        if self.git(&["rev-parse", "--verify", &tip])? != local.tip {
            return Err(ReadError::new("the branch moved since it was read"));
        }

        self.git(&["branch", "-D", &local.name]).map(drop)
    }
}

pub(crate) const fn word(why: Cull) -> &'static str {
    match why {
        Cull::Merged => "merged",
        Cull::Closed => "closed",
        Cull::Pushed => "pushed",
    }
}

/// [`cull_after_rm`]'s input: each repo's claimed branch and stack layers, read before the worktree (which holds the stack's catalog) goes.
pub(crate) fn candidates(root: &Path, claims: &[Claim]) -> Vec<(String, Vec<String>)> {
    claims
        .iter()
        .filter_map(|claim| {
            let branch = claim.branch.clone().filter(|name| !name.is_empty())?;
            let mut names = ob_stacks::stack_branches(root, &claim.repo, &branch);

            names.push(branch);

            Some((claim.repo.clone(), names))
        })
        .collect()
}

/// The branches a cull of one repo deleted or could not delete, as log entries.
fn record_cull(log: &Log, repo: &str, report: &Report) {
    let what = ("cull", "delete-branch");

    for (local, why) in &report.culled {
        let why = format!("{}; was {}", word(*why), local.tip);
        log.note(&Note::done(what, &why).repo(repo).target(&local.name));
    }
    for (name, fault) in &report.failed {
        log.note(&Note::failed(what, &fault.why).repo(repo).target(name));
    }
}

/// One scheduled cull of a repo, as log entries; a dry run deletes nothing.
pub(crate) fn record_run(log: &Log, repo: &str, report: &Report, dry_run: bool) {
    if !dry_run {
        record_cull(log, repo, report);
    }
    record_cull_scan(log, repo, report, dry_run);
}

/// The scheduled cull's own entry when it deleted nothing from a repo.
fn record_cull_scan(log: &Log, repo: &str, report: &Report, dry_run: bool) {
    let why = match (report.culled.is_empty(), dry_run) {
        (true, _) if report.failed.is_empty() => "no branch to delete",
        (false, true) => "dry run: branches left in place",
        _ => return,
    };

    log.note(&Note::idle(("cull", "scan"), why).repo(repo));
}

/// What `rm` said about one repo's branches: each deletion with the tip it can be recovered from, and each kept for unrecoverable work.
fn say_rm(repo: &str, report: &Report, err: &mut dyn Write) {
    for (local, why) in &report.culled {
        drop(writeln!(
            err,
            "deleted branch {} of {repo} ({}, was {})",
            local.name,
            word(*why),
            local.tip
        ));
    }

    for (local, why) in &report.kept {
        if let Keep::Unique(commits) = why {
            drop(writeln!(
                err,
                "kept branch {} of {repo}: {commits} commits are on no remote and in no PR",
                local.name
            ));
        }
    }
}

/// Deletes the removed workspace's leftovers by the `branches prune` rules. A failure only warns: the next `branches prune` finds what is left.
pub(crate) fn cull_after_rm(
    plan: &Plan<'_>,
    claimed_by_others: &dyn Fn(&str) -> Result<HashSet<String>, ReadError>,
    found: &[(String, Vec<String>)],
    err: &mut dyn Write,
) {
    let Ok(specs) = read_repos(&plan.env.root) else {
        return;
    };
    let limits = Limits {
        git: plan.git_limit,
        ..Limits::default()
    };
    let run = Processes {
        path: (plan.var)("PATH"),
        limits,
    };

    for (repo, names) in found {
        let Some(spec) = specs.iter().find(|spec| &spec.name == repo) else {
            continue;
        };
        let done = claimed_by_others(repo).and_then(|claimed| {
            let real = Real {
                root: &plan.env.root,
                spec,
                claimed,
                run: &run,
                limits,
            };

            prune(&real, Some(names), false)
        });

        match done {
            Ok(report) => {
                let log = ob_automation::root_log(&plan.env.root, &plan.env.meta());
                record_cull(&log, repo, &report);
                say_rm(repo, &report, err);
            }
            Err(why) => drop(writeln!(
                err,
                "warning: kept {}'s branches in {repo}: {why}",
                plan.ws
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use pretty_assertions::assert_eq;

    use super::*;
    use crate::cleanup_rounds::Ran;

    struct Forge {
        reply: &'static str,
        asked: Mutex<Vec<Vec<String>>>,
    }

    impl Runner for Forge {
        fn run(&self, cmd: &[&str], _: &Path) -> Ran {
            let heads = cmd
                .iter()
                .filter(|word| word.starts_with('h'))
                .map(|word| (*word).to_owned())
                .collect();

            self.asked.lock().unwrap().push(heads);

            Ran::ok(self.reply)
        }
    }

    #[test]
    fn prune_asks_for_its_branches_and_not_again_for_a_finished_one() {
        let root = tempfile::tempdir().unwrap();
        let forge = Forge {
            reply: r#"{"data":{"repository":{
                "b0":{"nodes":[{"headRefName":"done","headRefOid":"a1","state":"MERGED"}]},
                "b1":{"nodes":[{"headRefName":"open","headRefOid":"b2","state":"OPEN"}]}}}}"#,
            asked: Mutex::default(),
        };
        let spec = RepoSpec {
            name: "app".to_owned(),
            url: String::new(),
            default_branch: None,
        };
        let real = Real {
            root: root.path(),
            spec: &spec,
            claimed: HashSet::new(),
            run: &forge,
            limits: Limits::default(),
        };
        let locals = [("done", "a1"), ("open", "b2")].map(|(name, tip)| Local {
            name: name.to_owned(),
            tip: tip.to_owned(),
        });
        let states = |prs: Vec<Pr>| {
            prs.into_iter()
                .map(|pr| (pr.head, pr.state))
                .collect::<Vec<_>>()
        };
        let want = vec![
            ("done".to_owned(), PrState::Merged),
            ("open".to_owned(), PrState::Open),
        ];

        assert_eq!(states(real.prs(&locals, true)), want);
        real.prs(&locals[..1], true);
        real.prs(&locals[1..], true);
        real.prs(&locals[..1], false);

        assert_eq!(
            *forge.asked.lock().unwrap(),
            [
                vec!["h0=done".to_owned(), "h1=open".to_owned()],
                vec!["h0=open".to_owned()],
                vec!["h0=done".to_owned()],
            ]
        );
    }
}
