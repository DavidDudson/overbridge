//! Why a branch or PR may not be opened, readied or merged: review feedback, a base conflict or a failing check
//! on its head. Every answer is read live, and state that cannot be read is itself a reason.

use std::path::{Path, PathBuf};
use std::time::Duration;

use ob_git::{GitCall, run_git};
use ob_prlist::Check;
use serde_json::Value;

/// The `gh pr view --json` fields [`pr_blockers`] reads.
pub const PR_FIELDS: &str =
    "number,state,headRefName,headRefOid,baseRefName,mergeable,reviewDecision,statusCheckRollup";

const LIMIT: Duration = Duration::from_secs(120);

const THREADS: &str = "query($owner:String!,$name:String!,$number:Int!){repository(owner:$owner,name:$name){pullRequest(number:$number){reviewThreads(first:100){pageInfo{hasNextPage} nodes{isResolved}}}}}";

const ROLLUP: &str = "query($owner:String!,$name:String!,$oid:GitObjectID!){repository(owner:$owner,name:$name){object(oid:$oid){... on Commit{statusCheckRollup{contexts(first:100){pageInfo{hasNextPage} nodes{... on CheckRun{name status conclusion} ... on StatusContext{context state}}}}}}}}}";

/// The bare clone of the registered repo whose origin is `slug`.
#[must_use]
pub fn clone_of(root: &Path, slug: &str) -> Option<PathBuf> {
    ob_config::registry(root)
        .into_iter()
        .find(|(_, found)| found.eq_ignore_ascii_case(slug))
        .map(|(name, _)| ob_git::bare_path(root, &name))
        .filter(|path| path.exists())
}

/// `gh`'s stdout for these words, or why there is none.
pub type GhRead<'a> = dyn Fn(&[&str]) -> Result<String, String> + 'a;

/// Where a gate reads from: `gh`, `git` and the `owner/name` it asks about.
#[derive(Clone, Copy)]
pub struct Reads<'a> {
    pub gh: &'a GhRead<'a>,
    pub tree: &'a dyn Tree,
    pub repo: &'a str,
}

impl std::fmt::Debug for Reads<'_> {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("Reads")
            .field("repo", &self.repo)
            .finish_non_exhaustive()
    }
}

/// The git reads the gate makes, in a clone of the repo.
pub trait Tree {
    /// Whether merging `head` into `base`, as origin has it now, conflicts.
    ///
    /// # Errors
    /// The fetch or the trial merge failed.
    fn conflicts(&self, dir: &Path, base: &str, head: &str) -> Result<bool, String>;

    /// The commit origin has for `branch`; none when it is not pushed.
    ///
    /// # Errors
    /// Origin could not be asked.
    fn remote_tip(&self, dir: &Path, branch: &str) -> Result<Option<String>, String>;
}

/// The real `git`, time-limited.
#[derive(Debug, Clone, Copy)]
pub struct GitTree;

fn git(dir: &Path, args: &[&str]) -> Result<String, String> {
    let done = run_git(Some(dir), args, LIMIT).map_err(|fault| fault.to_string())?;

    if done.ok {
        Ok(done.stdout.trim().to_owned())
    } else {
        Err(done
            .stderr
            .lines()
            .next()
            .unwrap_or("git failed")
            .to_owned())
    }
}

impl Tree for GitTree {
    fn conflicts(&self, dir: &Path, base: &str, head: &str) -> Result<bool, String> {
        let tracked = format!("refs/remotes/origin/{base}");
        let refspec = format!("+refs/heads/{base}:{tracked}");

        git(dir, &["fetch", "--quiet", "--no-tags", "origin", &refspec])?;
        if git(dir, &["cat-file", "-e", &format!("{head}^{{commit}}")]).is_err() {
            git(dir, &["fetch", "--quiet", "--no-tags", "origin", head])?;
        }
        let trial = GitCall::at(dir)
            .args([
                "merge-tree",
                "--write-tree",
                "--no-messages",
                &tracked,
                head,
            ])
            .output(LIMIT)
            .map_err(|fault| fault.to_string())?;

        match trial.code {
            Some(0) => Ok(false),
            Some(1) => Ok(true),
            _ => Err(String::from_utf8_lossy(&trial.stderr).trim().to_owned()),
        }
    }

    fn remote_tip(&self, dir: &Path, branch: &str) -> Result<Option<String>, String> {
        let name = format!("refs/heads/{branch}");
        let listed = git(dir, &["ls-remote", "origin", &name])?;

        Ok(listed.lines().find_map(|line| {
            let (sha, found) = line.split_once('\t')?;

            (found == name).then(|| sha.to_owned())
        }))
    }
}

/// The text at `key`, empty when it is not there.
fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or("")
}

fn graphql(gh: &GhRead<'_>, query: &str, repo: &str, variable: [&str; 2]) -> Result<Value, String> {
    let (owner, name) = repo.split_once('/').ok_or("the repo is not owner/name")?;
    let [flag, pair] = variable;
    let reply = gh(&[
        "api",
        "graphql",
        "-f",
        &format!("query={query}"),
        "-f",
        &format!("owner={owner}"),
        "-f",
        &format!("name={name}"),
        flag,
        pair,
    ])?;

    serde_json::from_str(&reply).map_err(|err| format!("unreadable gh reply: {err}"))
}

/// A connection's nodes, when this page holds them all.
fn all_nodes(connection: Option<&Value>) -> Option<&Vec<Value>> {
    connection
        .filter(|found| found.pointer("/pageInfo/hasNextPage") == Some(&Value::Bool(false)))?
        .get("nodes")?
        .as_array()
}

fn open_threads(gh: &GhRead<'_>, repo: &str, number: u64) -> Result<Option<String>, String> {
    let reply = graphql(gh, THREADS, repo, ["-F", &format!("number={number}")])?;
    let nodes = all_nodes(reply.pointer("/data/repository/pullRequest/reviewThreads"))
        .ok_or("not every review thread was read")?;
    let open = nodes
        .iter()
        .filter(|thread| thread.get("isResolved") != Some(&Value::Bool(true)))
        .count();

    Ok((open > 0).then(|| format!("{open} unresolved review thread(s)")))
}

fn failing(rollup: &[Value]) -> Option<String> {
    let field = |row: &Value, key: &str| row.get(key).and_then(Value::as_str).map(str::to_owned);
    let checks: Vec<Check> = rollup
        .iter()
        .map(|row| Check {
            name: field(row, "name"),
            context: field(row, "context"),
            status: field(row, "status"),
            conclusion: field(row, "conclusion"),
            state: field(row, "state"),
            ..Check::default()
        })
        .collect();
    let failed = ob_gh::failing_checks(&checks);

    (!failed.is_empty()).then(|| format!("failing check(s) on the head: {}", failed.join(", ")))
}

fn conflict(
    tree: &dyn Tree,
    dir: Option<&Path>,
    base: &str,
    head: &str,
) -> Result<Option<String>, String> {
    let dir = dir.ok_or("there is no clone of the repo to re-test the merge in")?;

    if base.is_empty() || head.is_empty() {
        return Err("the base or head is unknown".to_owned());
    }

    Ok(tree
        .conflicts(dir, base, head)?
        .then(|| format!("conflicts with its base `{base}`")))
}

/// One read as reasons: what it found, or why it could not look.
fn reason(what: &str, read: Result<Option<String>, String>) -> Option<String> {
    read.unwrap_or_else(|why| Some(format!("could not read its {what}: {why}")))
}

/// Why the PR in `pr`, a `gh pr view --json` of [`PR_FIELDS`], may not ship. A PR that is not open is left to
/// `gh`.
#[must_use]
pub fn pr_blockers(reads: Reads<'_>, dir: Option<&Path>, pr: &Value) -> Vec<String> {
    let Reads { gh, tree, repo } = reads;
    match text(pr, "state") {
        "OPEN" => {}
        "CLOSED" | "MERGED" => return Vec::new(),
        _ => return vec!["could not read the state of the PR".to_owned()],
    }
    let changes = (text(pr, "reviewDecision") == "CHANGES_REQUESTED")
        .then(|| "a reviewer requested changes".to_owned());
    let threads = pr
        .get("number")
        .and_then(Value::as_u64)
        .ok_or_else(|| "gh named no number".to_owned())
        .and_then(|number| open_threads(gh, repo, number));
    let base = text(pr, "baseRefName");
    let merged = if text(pr, "mergeable") == "CONFLICTING" {
        Ok(Some(format!("conflicts with its base `{base}`")))
    } else {
        conflict(tree, dir, base, text(pr, "headRefOid"))
    };
    let checks = pr
        .get("statusCheckRollup")
        .and_then(Value::as_array)
        .ok_or_else(|| "gh listed none".to_owned())
        .map(|rollup| failing(rollup));

    [
        changes,
        reason("review threads", threads),
        reason("merge with its base", merged),
        reason("checks", checks),
    ]
    .into_iter()
    .flatten()
    .collect()
}

fn head_checks(gh: &GhRead<'_>, repo: &str, sha: &str) -> Result<Option<String>, String> {
    let reply = graphql(gh, ROLLUP, repo, ["-f", &format!("oid={sha}")])?;
    let commit = reply
        .pointer("/data/repository/object")
        .ok_or("gh named no commit")?;

    match commit.get("statusCheckRollup") {
        // a commit GitHub does not have, or one nothing has checked
        None | Some(Value::Null) => Ok(None),
        Some(rollup) => all_nodes(rollup.get("contexts"))
            .map(|nodes| failing(nodes))
            .ok_or_else(|| "not every check was read".to_owned()),
    }
}

/// Why no PR may be opened from `branch` into `base`, else the default branch.
#[must_use]
pub fn branch_blockers(
    reads: Reads<'_>,
    dir: &Path,
    branch: &str,
    base: Option<&str>,
) -> Vec<String> {
    let Reads { gh, tree, repo } = reads;
    let base = base.map_or_else(
        || {
            let reply = gh(&["repo", "view", repo, "--json", "defaultBranchRef"])?;
            let found: Option<Value> = serde_json::from_str(&reply).ok();

            found
                .as_ref()
                .and_then(|info| info.pointer("/defaultBranchRef/name")?.as_str())
                .map(str::to_owned)
                .ok_or_else(|| "gh named no default branch".to_owned())
        },
        |named| Ok(named.to_owned()),
    );
    let tip = tree.remote_tip(dir, branch);
    let merged = base.and_then(|base| {
        let pushed = tip.clone()?;
        let head = pushed.unwrap_or_else(|| format!("refs/heads/{branch}"));

        conflict(tree, Some(dir), &base, &head)
    });
    let checks = tip.and_then(|pushed| pushed.map_or(Ok(None), |sha| head_checks(gh, repo, &sha)));

    [
        reason("merge with its base", merged),
        reason("checks", checks),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// The refusal a ship path prints; none when nothing blocks.
#[must_use]
pub fn blocked(blockers: &[String]) -> Option<String> {
    (!blockers.is_empty()).then(|| {
        format!(
            "not shipped: {}. Fix this first; pushing a fix is allowed",
            blockers.join("; ")
        )
    })
}

#[cfg(test)]
mod tests;
