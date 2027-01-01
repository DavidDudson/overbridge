//! Why a branch or PR may not be opened, readied or merged: review feedback, a base conflict or a failing check
//! on its head. Every answer is read live, and state that cannot be read is itself a reason.

use std::path::{Path, PathBuf};
use std::time::Duration;

use ob_forge::Forge;
use ob_git::{GitCall, run_git};
use ob_prlist::{Bots, Check};
use serde_json::Value;

/// The `gh pr view --json` fields [`pr_blockers`] reads.
pub const PR_FIELDS: &str =
    "number,state,headRefName,headRefOid,baseRefName,mergeable,reviewDecision,statusCheckRollup";

const LIMIT: Duration = Duration::from_secs(120);

const THREADS: &str = "query($owner:String!,$name:String!,$number:Int!,$after:String){repository(owner:$owner,name:$name){pullRequest(number:$number){reviewThreads(first:100,after:$after){pageInfo{hasNextPage endCursor} nodes{isResolved}}}}}";

const ROLLUP: &str = "query($owner:String!,$name:String!,$oid:GitObjectID!,$after:String){repository(owner:$owner,name:$name){object(oid:$oid){... on Commit{statusCheckRollup{contexts(first:100,after:$after){pageInfo{hasNextPage endCursor} nodes{... on CheckRun{name status conclusion} ... on StatusContext{context state}}}}}}}}}";

/// The bare clone of the registered repo whose origin is `slug`.
#[must_use]
pub fn clone_of(root: &Path, slug: &str) -> Option<PathBuf> {
    ob_config::registry(root)
        .into_iter()
        .find(|(_, found)| found.eq_ignore_ascii_case(slug))
        .map(|(name, _)| ob_git::bare_path(root, &name))
        .filter(|path| path.exists())
}

/// Most pages of one list read, 100 rows each.
const PAGES: usize = 50;

/// Why something the gate needs could not be read.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ReadError {
    #[error("{0}")]
    Gh(String),
    #[error("{0}")]
    Git(String),
    #[error("unreadable gh reply: {0}")]
    Reply(String),
    #[error("{0}")]
    Missing(&'static str),
}

/// `gh`'s stdout for these words, or why there is none.
pub type GhRead<'a> = dyn Fn(&[&str]) -> Result<String, ReadError> + 'a;

/// A clone to test the merge in, and its remote of the repo the PR is into.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct At {
    pub dir: PathBuf,
    pub remote: String,
}

/// The clone to test a merge into `repo` in: `worktree` when it has a remote of it, else its bare clone.
#[must_use]
pub fn locate(tree: &dyn Tree, root: &Path, worktree: Option<&Path>, repo: &str) -> Option<At> {
    let own = worktree.and_then(|dir| {
        let remote = tree.remote_of(dir, repo).ok()??;

        Some(At {
            dir: dir.to_path_buf(),
            remote,
        })
    });

    own.or_else(|| {
        clone_of(root, repo).map(|dir| At {
            dir,
            remote: "origin".to_owned(),
        })
    })
}

/// Where a gate reads from: `gh`, `git` and the `owner/name` it asks about.
#[derive(Clone, Copy)]
pub struct Reads<'a> {
    pub bots: Bots,
    pub forge: Forge,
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
    /// The name of the clone's remote of `repo`.
    ///
    /// # Errors
    /// The remotes could not be listed.
    fn remote_of(&self, dir: &Path, repo: &str) -> Result<Option<String>, ReadError>;

    /// Whether merging `head` into `base` conflicts: `base` as `remote` has it now, else the local branch.
    ///
    /// # Errors
    /// The fetch or the trial merge failed.
    fn conflicts(
        &self,
        dir: &Path,
        remote: Option<&str>,
        base: &str,
        head: &str,
    ) -> Result<bool, ReadError>;

    /// The commit `remote` has for `branch`; none when it is not pushed.
    ///
    /// # Errors
    /// The remote could not be asked.
    fn remote_tip(
        &self,
        dir: &Path,
        remote: &str,
        branch: &str,
    ) -> Result<Option<String>, ReadError>;

    /// The commit the local `branch` is at.
    ///
    /// # Errors
    /// There is no such branch, or git failed.
    fn local_tip(&self, dir: &Path, branch: &str) -> Result<String, ReadError>;
}

/// The real `git`, time-limited.
#[derive(Debug, Clone, Copy)]
pub struct GitTree;

fn git(dir: &Path, args: &[&str]) -> Result<String, ReadError> {
    let done =
        run_git(Some(dir), args, LIMIT).map_err(|fault| ReadError::Git(fault.to_string()))?;

    if done.ok {
        Ok(done.stdout.trim().to_owned())
    } else {
        let why = done.stderr.lines().next().unwrap_or("git failed");

        Err(ReadError::Git(why.to_owned()))
    }
}

impl Tree for GitTree {
    fn remote_of(&self, dir: &Path, repo: &str) -> Result<Option<String>, ReadError> {
        let listed = git(dir, &["remote", "-v"])?;

        Ok(listed.lines().find_map(|line| {
            let mut words = line.split_whitespace();
            let (name, url) = (words.next()?, words.next()?);
            let found = slug(url)?;

            found.eq_ignore_ascii_case(repo).then(|| name.to_owned())
        }))
    }

    fn conflicts(
        &self,
        dir: &Path,
        remote: Option<&str>,
        base: &str,
        head: &str,
    ) -> Result<bool, ReadError> {
        let tracked = match remote {
            Some(remote) => {
                let tracked = format!("refs/remotes/{remote}/{base}");
                let refspec = format!("+refs/heads/{base}:{tracked}");

                git(dir, &["fetch", "--quiet", "--no-tags", remote, &refspec])?;
                tracked
            }
            None => format!("refs/heads/{base}"),
        };
        if git(dir, &["cat-file", "-e", &format!("{head}^{{commit}}")]).is_err() {
            let from = remote.unwrap_or("origin");

            git(dir, &["fetch", "--quiet", "--no-tags", from, head])?;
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
            .map_err(|fault| ReadError::Git(fault.to_string()))?;

        match trial.code {
            Some(0) => Ok(false),
            Some(1) => Ok(true),
            _ => Err(ReadError::Git(
                String::from_utf8_lossy(&trial.stderr).trim().to_owned(),
            )),
        }
    }

    fn remote_tip(
        &self,
        dir: &Path,
        remote: &str,
        branch: &str,
    ) -> Result<Option<String>, ReadError> {
        let name = format!("refs/heads/{branch}");
        let listed = git(dir, &["ls-remote", remote, &name])?;

        Ok(listed.lines().find_map(|line| {
            let (sha, found) = line.split_once('\t')?;

            (found == name).then(|| sha.to_owned())
        }))
    }

    fn local_tip(&self, dir: &Path, branch: &str) -> Result<String, ReadError> {
        let name = format!("refs/heads/{branch}^{{commit}}");

        git(dir, &["rev-parse", "--verify", "--quiet", &name])
    }
}

/// The text at `key`, empty when it is not there.
fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or("")
}

fn graphql(
    gh: &GhRead<'_>,
    query: &str,
    repo: &str,
    variables: &[&str],
) -> Result<Value, ReadError> {
    let (owner, name) = repo
        .split_once('/')
        .ok_or(ReadError::Missing("the repo is not owner/name"))?;
    let fixed = [
        format!("query={query}"),
        format!("owner={owner}"),
        format!("name={name}"),
    ];
    let args: Vec<&str> = ["api", "graphql"]
        .into_iter()
        .chain(fixed.iter().flat_map(|pair| ["-f", pair]))
        .chain(variables.iter().copied())
        .collect();

    serde_json::from_str(&gh(&args)?).map_err(|err| ReadError::Reply(err.to_string()))
}

/// Every node of a paged connection: `page` reads it after a cursor, none when there is none of it.
fn all_nodes(
    page: impl Fn(&[&str]) -> Result<Option<Value>, ReadError>,
) -> Result<Vec<Value>, ReadError> {
    let torn = ReadError::Missing("a page of it was not read");
    let mut nodes = Vec::new();
    let mut after: Option<String> = None;

    for _ in 0..PAGES {
        let cursor = after.as_ref().map(|cursor| format!("after={cursor}"));
        let variables: Vec<&str> = cursor.iter().flat_map(|pair| ["-f", pair]).collect();
        let Some(connection) = page(&variables)? else {
            return Ok(nodes);
        };
        let found = connection.get("nodes").and_then(Value::as_array);

        nodes.extend(found.ok_or_else(|| torn.clone())?.iter().cloned());
        match connection.pointer("/pageInfo/hasNextPage") {
            Some(Value::Bool(false)) => return Ok(nodes),
            Some(Value::Bool(true)) => {
                after = connection
                    .pointer("/pageInfo/endCursor")
                    .and_then(Value::as_str)
                    .map(str::to_owned);
            }
            _ => return Err(torn),
        }
        if after.is_none() {
            return Err(torn);
        }
    }

    Err(ReadError::Missing("it has too many pages"))
}

fn open_threads(gh: &GhRead<'_>, repo: &str, number: u64) -> Result<Option<String>, ReadError> {
    let number = format!("number={number}");
    let nodes = all_nodes(|cursor| {
        let variables = [&["-F", number.as_str()], cursor].concat();
        let reply = graphql(gh, THREADS, repo, &variables)?;

        reply
            .pointer("/data/repository/pullRequest/reviewThreads")
            .cloned()
            .ok_or(ReadError::Missing("gh named none"))
            .map(Some)
    })?;
    let open = nodes
        .iter()
        .filter(|thread| thread.get("isResolved") != Some(&Value::Bool(true)))
        .count();

    Ok((open > 0).then(|| format!("{open} unresolved review thread(s)")))
}

fn failing((bots, forge): (Bots, Forge), rollup: &[Value]) -> Option<String> {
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
    let failed = (forge.failing_checks)(bots, &checks);

    (!failed.is_empty()).then(|| format!("failing check(s) on the head: {}", failed.join(", ")))
}

fn conflict(
    tree: &dyn Tree,
    dir: &Path,
    remote: Option<&str>,
    base: &str,
    head: &str,
) -> Result<Option<String>, ReadError> {
    if base.is_empty() || head.is_empty() {
        return Err(ReadError::Missing("the base or head is unknown"));
    }

    Ok(tree
        .conflicts(dir, remote, base, head)?
        .then(|| format!("conflicts with its base `{base}`")))
}

/// One read as reasons: what it found, or why it could not look.
fn reason(finding: Finding) -> Option<String> {
    finding.unwrap_or_else(|(what, why)| Some(format!("could not read its {what}: {why}")))
}

/// One thing looked at: the blocker found, none, or what could not be read and why.
type Finding = Result<Option<String>, (&'static str, ReadError)>;

/// Why the PR in `pr`, a `gh pr view --json` of [`PR_FIELDS`], may not ship. A PR that is not open is left to
/// `gh`.
#[must_use]
pub fn pr_blockers(reads: Reads<'_>, at: Option<&At>, pr: &Value) -> Vec<String> {
    looked_at(reads, at, pr)
        .into_iter()
        .filter_map(reason)
        .collect()
}

/// As [`pr_blockers`], but only what was read: for an action that must not follow from a failed read.
#[must_use]
pub fn found_blockers(reads: Reads<'_>, at: Option<&At>, pr: &Value) -> Vec<String> {
    looked_at(reads, at, pr)
        .into_iter()
        .filter_map(|finding| finding.ok().flatten())
        .collect()
}

fn looked_at(reads: Reads<'_>, at: Option<&At>, pr: &Value) -> Vec<Finding> {
    let Reads {
        bots,
        forge,
        gh,
        tree,
        repo,
    } = reads;
    match text(pr, "state") {
        "OPEN" => {}
        "CLOSED" | "MERGED" => return Vec::new(),
        _ => {
            let why = ReadError::Missing("gh named no state");

            return vec![Err(("state", why))];
        }
    }
    let changes = (text(pr, "reviewDecision") == "CHANGES_REQUESTED")
        .then(|| "a reviewer requested changes".to_owned());
    let threads = pr
        .get("number")
        .and_then(Value::as_u64)
        .ok_or(ReadError::Missing("gh named no number"))
        .and_then(|number| open_threads(gh, repo, number));
    let base = text(pr, "baseRefName");
    let merged = if text(pr, "mergeable") == "CONFLICTING" {
        Ok(Some(format!("conflicts with its base `{base}`")))
    } else {
        at.ok_or(ReadError::Missing(
            "there is no clone of the repo to re-test the merge in",
        ))
        .and_then(|at| {
            let head = text(pr, "headRefOid");

            conflict(tree, &at.dir, Some(&at.remote), base, head)
        })
    };
    let checks = pr
        .get("statusCheckRollup")
        .and_then(Value::as_array)
        .ok_or(ReadError::Missing("gh listed none"))
        .map(|rollup| failing((bots, forge), rollup));

    vec![
        Ok(changes),
        threads.map_err(|why| ("review threads", why)),
        merged.map_err(|why| ("merge with its base", why)),
        checks.map_err(|why| ("checks", why)),
    ]
}

fn head_checks(
    (bots, forge): (Bots, Forge),
    gh: &GhRead<'_>,
    repo: &str,
    sha: &str,
) -> Result<Option<String>, ReadError> {
    let oid = format!("oid={sha}");
    let nodes = all_nodes(|cursor| {
        let variables = [&["-f", oid.as_str()], cursor].concat();
        let reply = graphql(gh, ROLLUP, repo, &variables)?;
        let commit = reply
            .pointer("/data/repository/object")
            .ok_or(ReadError::Missing("gh named no commit"))?;

        // a commit the remote repo lacks, or one nothing has checked, has no rollup
        Ok(commit.pointer("/statusCheckRollup/contexts").cloned())
    })?;

    Ok(failing((bots, forge), &nodes))
}

/// The default branch of `repo`.
fn default_branch(gh: &GhRead<'_>, repo: &str) -> Result<String, ReadError> {
    let reply = gh(&["repo", "view", repo, "--json", "defaultBranchRef"])?;
    let found: Option<Value> = serde_json::from_str(&reply).ok();

    found
        .as_ref()
        .and_then(|info| info.pointer("/defaultBranchRef/name")?.as_str())
        .map(str::to_owned)
        .ok_or(ReadError::Missing("gh named no default branch"))
}

/// Why no PR may be opened from `branch`, which the clone's `origin` (`head_repo`) holds, into `base`, else the
/// default branch.
#[must_use]
pub fn branch_blockers(
    reads: Reads<'_>,
    at: &At,
    head_repo: &str,
    branch: &str,
    base: Option<&str>,
) -> Vec<String> {
    let Reads {
        bots,
        forge,
        gh,
        tree,
        repo,
    } = reads;
    let base = base.map_or_else(|| default_branch(gh, repo), |named| Ok(named.to_owned()));
    let tip = tree.remote_tip(&at.dir, "origin", branch);
    let merged = base.and_then(|base| {
        let pushed = tip.clone()?;
        let head = pushed.unwrap_or_else(|| format!("refs/heads/{branch}"));
        // a stack parent may not be pushed yet
        let known = tree.remote_tip(&at.dir, &at.remote, &base)?;
        let remote = known.map(|_| at.remote.as_str());

        conflict(tree, &at.dir, remote, &base, &head)
    });
    let checks = tip.and_then(|pushed| {
        pushed.map_or(Ok(None), |sha| {
            head_checks((bots, forge), gh, head_repo, &sha)
        })
    });

    [
        merged.map_err(|why| ("merge with its base", why)),
        checks.map_err(|why| ("checks", why)),
    ]
    .into_iter()
    .filter_map(reason)
    .collect()
}

/// Why no PR may be opened for the local `branch`, which is about to be pushed to `head_repo`.
///
/// Unlike [`branch_blockers`] it reads the commit that will be pushed, so a fix not yet on the remote counts.
/// `base` is fetched from the remote, or with `local_base` is a layer pushed along with it.
#[must_use]
pub fn local_blockers(
    reads: Reads<'_>,
    at: &At,
    head_repo: &str,
    branch: &str,
    (base, local_base): (&str, bool),
) -> Vec<String> {
    let Reads {
        bots,
        forge,
        gh,
        tree,
        ..
    } = reads;
    let tip = tree.local_tip(&at.dir, branch);
    let remote = (!local_base).then_some(at.remote.as_str());
    let merged = tip
        .clone()
        .and_then(|head| conflict(tree, &at.dir, remote, base, &head));
    // a commit nothing pushed yet has no checks
    let checks = tip.and_then(|sha| head_checks((bots, forge), gh, head_repo, &sha));

    [
        merged.map_err(|why| ("merge with its base", why)),
        checks.map_err(|why| ("checks", why)),
    ]
    .into_iter()
    .filter_map(reason)
    .collect()
}

/// `owner/name` of a remote URL.
#[must_use]
pub fn slug(url: &str) -> Option<String> {
    url.parse::<ob_ids::GithubRepo>()
        .ok()
        .map(|repo| repo.to_string())
}

/// The repo `gh` opens and merges PRs in from its working folder.
#[must_use]
pub fn base_repo(gh: &GhRead<'_>) -> Option<String> {
    let reply = gh(&["repo", "view", "--json", "nameWithOwner"]).ok()?;
    let found: Value = serde_json::from_str(&reply).ok()?;

    Some(found.get("nameWithOwner")?.as_str()?.to_owned())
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
