//! The real git and forge behind `branches::prune`, and the sweep after `rm`.

use std::collections::HashSet;
use std::io::Write;
use std::path::Path;

use ob_git::RepoSpec;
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

    fn prs(&self) -> Vec<Pr> {
        let bare = ob_git::bare_path(self.root, &self.spec.name);
        let ran = self.run.run(
            &[
                "gh",
                "pr",
                "list",
                "--state",
                "all",
                "--limit",
                "5000",
                "--json",
                "headRefName,headRefOid,state",
            ],
            &bare,
        );
        let Ok(Value::Array(all)) = serde_json::from_str::<Value>(&ran.stdout) else {
            return Vec::new();
        };

        all.iter()
            .filter_map(|pr| {
                let text = |key: &str| pr.get(key).and_then(Value::as_str);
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
            })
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

/// What `rm` hands to [`cull_after_rm`]: each repo's claimed branch and the layers of its stack, read before the worktree (which holds the
/// stack's catalog) goes.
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

/// Delete what the removed workspace left behind in each repo, by the same rules as `branches prune`. A failure only warns: the workspace is
/// gone either way, and the next `branches prune` finds what is left.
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
            Ok(report) => say_rm(repo, &report, err),
            Err(why) => drop(writeln!(
                err,
                "warning: kept {}'s branches in {repo}: {why}",
                plan.ws
            )),
        }
    }
}
