//! What `cleanup_scan` needs about one workspace or orphan folder, from git, GitHub and the work-item
//! tracker. Every outside read goes through `Deps`, so tests need no git, `gh` or tracker.

use std::path::{Path, PathBuf};

use ob_proto::state::TASK_BRANCH_PREFIX;
use ob_stacks::{encode_component, head_pulls, landed};
use serde_json::Value;

use crate::cleanup_rounds::{Exec, ReadError};
use crate::cleanup_scan::{
    ClaimKind, ItemFact, PrFact, PrState, RepoFacts, StackState, WorkspaceFacts,
};
use crate::cleanup_tracker::Tracker;

/// The REST pulls endpoints of the repo `gh` finds in the working directory. They draw on the core budget, not GraphQL's.
const PULLS: &str = "repos/{owner}/{repo}/pulls";

/// What the scan asks the forge, the tracker and the repo's git config.
pub(crate) trait RemoteDeps {
    fn exec(&self) -> &dyn Exec;
    /// The repo's work-item tracker, or none when it has none or its config does not load.
    fn tracker(&self, repo: &str, wt: &Path) -> Option<Tracker>;
    /// The remote default branch, such as `origin/main`.
    fn default_ref(&self, repo: &str) -> Result<String, ReadError>;
    /// The layers (branch, PR) of the gh stack `branch` is in, this one included; empty unless the stack has more than one layer.
    fn stack_layers(&self, repo: &str, branch: Option<&str>) -> Vec<(String, Option<u64>)>;
    /// PRs searched per work item.
    fn pr_search_limit(&self) -> usize;
    /// The commits of the worktree's HEAD that neither `pr_head` nor the default branch holds; none when git cannot tell.
    fn leftover_commits(&self, wt: &Path, pr_head: &str) -> Option<Vec<String>>;
}

/// What the scan reads from this machine's workspace folders and agent state.
pub(crate) trait LocalDeps {
    fn agent(&self, ws: &str) -> Option<String>;
    /// The folder's strays; a folder that cannot be read is a read that failed, so the workspace is kept with the reason.
    fn stray_files(&self, ws: &str, repos: &[String]) -> Result<Vec<String>, ReadError>;
    fn open_proposals(&self, ws: &str) -> usize;
}

/// Every outside read the scan makes.
pub(crate) trait Deps: RemoteDeps + LocalDeps {}

impl<Both: RemoteDeps + LocalDeps> Deps for Both {}

/// A repo's claim in a workspace.
#[derive(Clone, Debug, Default)]
pub(crate) struct Claim {
    pub(crate) branch: Option<String>,
    pub(crate) pr: Option<u64>,
}

#[derive(Clone, Debug)]
pub(crate) struct TargetRepo {
    pub(crate) repo: String,
    pub(crate) wt: PathBuf,
    pub(crate) claim: Claim,
}

/// What the scan needs to find a workspace's worktrees: its repos and their claims.
#[derive(Clone, Debug)]
pub(crate) struct Target {
    pub(crate) ws: String,
    pub(crate) orphan: bool,
    pub(crate) repos: Vec<TargetRepo>,
    /// The agent's cleanup mark from state.
    pub(crate) mark: Option<Value>,
    /// The sweep's `markedForRemoval` from state.
    pub(crate) marked: Option<Value>,
    /// What the workspace was made for, from state.
    pub(crate) topic: Option<String>,
}

/// A value plus what went wrong getting it.
type Read<Found> = (Found, Vec<String>);

fn parse(text: &str) -> Option<Value> {
    serde_json::from_str(text).ok()
}

/// REST says `closed` for a merged PR too; only `merged_at` tells them apart.
fn rest_state(pull: &Value) -> Option<PrState> {
    if pull
        .get("merged_at")
        .is_some_and(|at| !at.is_null() && at != "")
    {
        return Some(PrState::Merged);
    }

    match pull.get("state").and_then(Value::as_str) {
        Some("open") => Some(PrState::Open),
        Some("closed") => Some(PrState::Closed),
        _ => None,
    }
}

fn pr_fact(pull: &Value, tracker: Option<&Tracker>) -> Option<PrFact> {
    let number = pull.get("number").and_then(Value::as_u64)?;
    let state = rest_state(pull)?;
    let branch = pull
        .pointer("/head/ref")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let title = pull
        .get("title")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let item = tracker.and_then(|found| {
        found
            .id_from_branch(&branch)
            .or_else(|| found.id_from_branch(title))
    });

    Some(PrFact {
        number,
        state,
        branch,
        url: pull
            .get("html_url")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
        item,
        head_sha: pull
            .pointer("/head/sha")
            .and_then(Value::as_str)
            .map(str::to_owned),
    })
}

const fn nothing_usable(stderr: &str) -> &str {
    if stderr.is_empty() {
        "gh printed nothing usable"
    } else {
        stderr
    }
}

/// PR number `number`; a PR that can't be read is a problem.
fn read_pr_number(
    number: u64,
    wt: &Path,
    deps: &dyn Deps,
    tracker: Option<&Tracker>,
) -> Read<Option<PrFact>> {
    let said = deps
        .exec()
        .run(&["gh", "api", &format!("{PULLS}/{number}")], wt);
    let pr = said
        .ok
        .then(|| parse(&said.stdout).and_then(|pull| pr_fact(&pull, tracker)))
        .flatten();

    match pr {
        Some(found) => (Some(found), Vec::new()),
        None => (
            None,
            vec![format!(
                "PR #{number} could not be read: {}",
                nothing_usable(&said.stderr)
            )],
        ),
    }
}

/// The PR from `branch`, an open one first. REST answers `[]` for a branch with no PR, so any other reply is a problem.
fn read_branch_pr(
    branch: &str,
    wt: &Path,
    deps: &dyn Deps,
    tracker: Option<&Tracker>,
) -> Read<Option<PrFact>> {
    let said = deps.exec().run(&["gh", "api", &head_pulls(branch)], wt);
    let listed = said.ok.then(|| parse(&said.stdout)).flatten();
    let Some(Value::Array(pulls)) = listed else {
        return (
            None,
            vec![format!(
                "PRs from {branch} could not be read: {}",
                nothing_usable(&said.stderr)
            )],
        );
    };
    let prs: Vec<PrFact> = pulls
        .iter()
        .filter_map(|pull| pr_fact(pull, tracker))
        .collect();
    let first = prs
        .iter()
        .find(|pr| pr.state == PrState::Open)
        .or_else(|| prs.first())
        .cloned();

    (first, Vec::new())
}

/// Whether `title` holds `id` as a whole word (`\bid\b`).
fn names_item(title: &str, id: &str) -> bool {
    let word = |letter: char| letter.is_alphanumeric() || letter == '_';

    title.match_indices(id).any(|(at, found)| {
        let before = title.get(..at).and_then(|head| head.chars().next_back());
        let after = title
            .get(at.saturating_add(found.len())..)
            .and_then(|tail| tail.chars().next());
        let edge = |letter: Option<char>, inner: Option<char>| {
            !(letter.is_some_and(word) && inner.is_some_and(word))
        };

        edge(before, id.chars().next()) && edge(after, id.chars().next_back())
    })
}

/// Every PR whose branch or title names item `id`, whatever branch it came from.
fn read_item_prs(id: &str, wt: &Path, deps: &dyn Deps, tracker: &Tracker) -> Read<Vec<PrFact>> {
    let query = format!("repo:{{owner}}/{{repo}}+is:pr+{}", encode_component(id));
    let said = deps.exec().run(
        &[
            "gh",
            "api",
            &format!(
                "search/issues?q={query}&per_page={}",
                deps.pr_search_limit()
            ),
        ],
        wt,
    );
    let items = said
        .ok
        .then(|| parse(&said.stdout))
        .flatten()
        .and_then(|found| found.get("items").and_then(Value::as_array).cloned());
    let Some(items) = items else {
        let why = if said.stderr.is_empty() {
            "the search reply had no items"
        } else {
            &said.stderr
        };

        return (
            Vec::new(),
            vec![format!("PRs for {id} could not be listed: {why}")],
        );
    };

    // Search hits carry no head branch, so each PR is read on its own. A failed read of a hit whose title
    // does not name the item is dropped: likely a PR that only mentions the id.
    let mut found = Vec::new();
    let mut problems = Vec::new();

    for hit in items.iter().filter(|hit| hit.is_object()) {
        let Some(number) = hit.get("number").and_then(Value::as_u64) else {
            continue;
        };
        let title = hit.get("title").and_then(Value::as_str).unwrap_or_default();
        let (pr, why) = read_pr_number(number, wt, deps, Some(tracker));

        if let Some(pr) = pr.filter(|read| read.item.as_deref() == Some(id)) {
            found.push(pr);
        }

        if names_item(title, id) {
            problems.extend(why);
        }
    }

    (found, problems)
}

/// Whether commit `sha` is part of a merged PR: a squash merge leaves the branch's commits on no remote branch.
fn in_merged_pr(sha: &str, wt: &Path, deps: &dyn Deps) -> bool {
    let said = deps.exec().run(
        &[
            "gh",
            "api",
            &format!("repos/{{owner}}/{{repo}}/commits/{sha}/pulls"),
        ],
        wt,
    );

    said.ok
        && matches!(parse(&said.stdout), Some(Value::Array(pulls))
            if pulls.iter().any(|pull| pull.get("merged_at").is_some_and(|at| !at.is_null() && at != "")))
}

// Unchecked git spawn: this file's git calls go through `cleanup_rounds::Processes`: time-limited, not counted
/// Stash entries made on `branch`. Stashes belong to the bare repo, so every worktree lists them all.
fn stashes_on(branch: Option<&str>, wt: &Path, deps: &dyn Deps) -> usize {
    let Some(branch) = branch.filter(|name| !name.is_empty()) else {
        return 0;
    };
    let listed = deps.exec().run(
        &[
            "git",
            "-C",
            &wt.to_string_lossy(),
            "stash",
            "list",
            "--format=%gs",
        ],
        wt,
    );
    let (wip, on) = (format!("WIP on {branch}:"), format!("On {branch}:"));

    listed
        .stdout
        .lines()
        .filter(|line| line.starts_with(&wip) || line.starts_with(&on))
        .count()
}

/// The local commit facts of one worktree. A git failure reads as unpushed work.
struct Commits {
    head: Option<String>,
    sha: Option<String>,
    dirty: bool,
    ahead: u64,
    unpushed: bool,
}

fn commit_facts(repo: &str, wt: &Path, deps: &dyn Deps) -> Result<Read<Commits>, ReadError> {
    let dir = wt.to_string_lossy();
    let git_in = |args: &[&str]| {
        let mut words = vec!["git", "-C", dir.as_ref()];
        words.extend_from_slice(args);

        deps.exec().run(&words, wt)
    };
    let head = Some(git_in(&["branch", "--show-current"]).stdout).filter(|name| !name.is_empty());
    let status = git_in(&["status", "--porcelain"]);
    let range = format!("{}..HEAD", deps.default_ref(repo)?);
    let ahead = git_in(&["rev-list", "--count", &range]);
    let off_remote = git_in(&["rev-list", "--count", "HEAD", "--not", "--remotes"]);
    let dirty = !status.ok || !status.stdout.is_empty();
    let sha = Some(git_in(&["rev-parse", "HEAD"]).stdout).filter(|id| !id.is_empty());
    let counted = ahead.stdout.parse::<u64>().ok().filter(|_| {
        !ahead.stdout.is_empty() && ahead.stdout.bytes().all(|byte| byte.is_ascii_digit())
    });

    let Some(count) = counted.filter(|_| status.ok && ahead.ok && off_remote.ok) else {
        return Ok((
            Commits {
                head,
                sha,
                dirty,
                ahead: 1,
                unpushed: true,
            },
            vec![format!(
                "{repo}: git could not read the worktree at {}",
                wt.display()
            )],
        ));
    };
    let unpushed =
        off_remote.stdout != "0" && !in_merged_pr(sha.as_deref().unwrap_or_default(), wt, deps);

    Ok((
        Commits {
            head,
            sha,
            dirty,
            ahead: count,
            unpushed,
        },
        Vec::new(),
    ))
}

fn branch_landed(branch: &str, wt: &Path, deps: &dyn Deps) -> Read<bool> {
    let dir = wt.to_string_lossy();
    let run = |words: &[&str]| deps.exec().run(words, wt);
    let said = run(&["gh", "api", &head_pulls(branch)]);
    let local = run(&[
        "git",
        "-C",
        &dir,
        "for-each-ref",
        "--format=%(objectname)",
        &format!("refs/heads/{branch}"),
    ]);
    let Some(pulls) = said.ok.then(|| parse(&said.stdout)).flatten() else {
        return (
            false,
            vec![format!(
                "PRs from {branch} could not be read: {}",
                nothing_usable(&said.stderr)
            )],
        );
    };
    let tip = local.stdout.trim();
    let contains =
        |head: &str| run(&["git", "-C", &dir, "merge-base", "--is-ancestor", tip, head]).ok;

    (local.ok && landed(&pulls, tip, contains), Vec::new())
}

/// Whether every other layer of the stack has a merged PR.
fn stack_merged(
    layers: &[(String, Option<u64>)],
    own: (Option<&str>, Option<u64>),
    wt: &Path,
    deps: &dyn Deps,
    tracker: Option<&Tracker>,
) -> Read<bool> {
    let (branch, own_pr) = own;
    let mut merged = true;
    let mut problems = Vec::new();

    for (layer, pr) in layers {
        if Some(layer.as_str()) == branch || (pr.is_some() && *pr == own_pr) {
            continue;
        }
        let Some(number) = pr else {
            let (found, more) = branch_landed(layer, wt, deps);

            problems.extend(more);
            merged &= found;
            continue;
        };
        let (read, more) = read_pr_number(*number, wt, deps, tracker);

        problems.extend(more);
        merged &= read.is_some_and(|found| found.state == PrState::Merged);
    }

    (merged, problems)
}

/// Whether HEAD holds unsaved commits, and their names when a merged PR's head tells them apart. A pushed commit the
/// merged PR lacks is as unsaved as an unpushed one.
fn unsaved_commits(
    commits: &Commits,
    pr: Option<&PrFact>,
    wt: &Path,
    deps: &dyn Deps,
) -> (bool, Vec<String>) {
    let merged_head = pr
        .filter(|found| found.state == PrState::Merged)
        .and_then(|found| found.head_sha.as_deref());
    let Some(head) = merged_head else {
        return (commits.unpushed, Vec::new());
    };

    match deps.leftover_commits(wt, head) {
        Some(left) if left.is_empty() => (false, left),
        left => (true, left.unwrap_or_default()),
    }
}

fn repo_facts(
    target: &TargetRepo,
    item_id: Option<&str>,
    tracker: Option<&Tracker>,
    deps: &dyn Deps,
) -> Result<Read<RepoFacts>, ReadError> {
    let TargetRepo { repo, wt, claim } = target;
    let (commits, mut problems) = commit_facts(repo, wt, deps)?;
    let branch = claim.branch.as_deref().filter(|name| !name.is_empty());
    let (pr, more) = match (claim.pr, branch) {
        (Some(number), _) => read_pr_number(number, wt, deps, tracker),
        (None, Some(name)) => read_branch_pr(name, wt, deps, tracker),
        (None, None) => (None, Vec::new()),
    };
    problems.extend(more);
    let searched = match (item_id, tracker) {
        (Some(id), Some(found)) if pr.as_ref().map(|read| read.state) != Some(PrState::Merged) => {
            read_item_prs(id, wt, deps, found)
        }
        _ => (Vec::new(), Vec::new()),
    };
    problems.extend(searched.1);
    let own = pr.as_ref().map(|read| read.number);
    let layers = deps.stack_layers(repo, branch);
    let (peers_merged, unread) = stack_merged(&layers, (branch, own), wt, deps, tracker);
    problems.extend(unread);
    let stack = match (layers.is_empty(), peers_merged) {
        (true, _) => StackState::Alone,
        (false, true) => StackState::Merged,
        (false, false) => StackState::Unfinished,
    };

    let (unpushed, leftover) = unsaved_commits(&commits, pr.as_ref(), wt, deps);

    Ok((
        RepoFacts {
            repo: repo.clone(),
            claim: branch.map(str::to_owned),
            head: commits.head.clone(),
            sha: commits.sha,
            kind: if branch.is_some_and(|name| name.starts_with(TASK_BRANCH_PREFIX)) {
                ClaimKind::Task
            } else {
                ClaimKind::Other
            },
            stack,
            dirty: commits.dirty,
            ahead: commits.ahead,
            unpushed,
            leftover,
            stashes: stashes_on(commits.head.as_deref().or(branch), wt, deps),
            pr,
            item_prs: searched
                .0
                .into_iter()
                .filter(|found| Some(found.number) != own)
                .collect(),
        },
        problems,
    ))
}

/// Read everything `classify` needs about one workspace or orphan folder; an error is a read that could not be made at all.
pub(crate) fn gather_facts(target: &Target, deps: &dyn Deps) -> Result<WorkspaceFacts, ReadError> {
    let with_tracker: Vec<(&TargetRepo, Tracker)> = target
        .repos
        .iter()
        .filter_map(|repo| {
            deps.tracker(&repo.repo, &repo.wt)
                .map(|found| (repo, found))
        })
        .collect();
    let first = with_tracker.first();
    let item_id = with_tracker
        .iter()
        .find(|(repo, _tracker)| {
            repo.claim
                .branch
                .as_deref()
                .is_some_and(|name| !name.is_empty())
        })
        .and_then(|(repo, found)| found.id_from_branch(repo.claim.branch.as_deref()?));
    // the repo the topic was made for reads it and its item, wherever it sorts
    let owner = target
        .topic
        .as_deref()
        .and_then(|topic| {
            with_tracker
                .iter()
                .find(|(repo, found)| found.topic_item(topic, &repo.repo).is_some())
        })
        .or(first);
    let named_id = owner
        .and_then(|(repo, found)| found.item_of(&target.ws, target.topic.as_deref(), &repo.repo));
    let fact = |id: Option<&String>,
                tracker: Option<&(&TargetRepo, Tracker)>|
     -> Result<Option<ItemFact>, ReadError> {
        let (Some(id), Some((_repo, found))) = (id, tracker) else {
            return Ok(None);
        };

        Ok(Some(ItemFact {
            id: id.clone(),
            status: found.status(id, deps.exec())?,
        }))
    };
    let item = fact(item_id.as_ref(), first)?;
    let named = if named_id == item_id {
        item.clone()
    } else {
        fact(named_id.as_ref(), owner)?
    };
    let looked_for = item_id.as_ref().or(named_id.as_ref());
    let mut repos = Vec::new();
    let mut problems = Vec::new();

    for repo in &target.repos {
        let tracker = deps.tracker(&repo.repo, &repo.wt);
        let (facts, why) =
            repo_facts(repo, looked_for.map(String::as_str), tracker.as_ref(), deps)?;
        repos.push(facts);
        problems.extend(why);
    }
    let agent = if target.orphan {
        None
    } else {
        deps.agent(&target.ws)
    };
    let folders: Vec<String> = target
        .repos
        .iter()
        .filter_map(|repo| repo.wt.file_name())
        .map(|name| name.to_string_lossy().into_owned())
        .collect();

    Ok(WorkspaceFacts {
        ws: target.ws.clone(),
        orphan: target.orphan,
        repos,
        item,
        named,
        mark: target.mark.clone(),
        marked: target.marked.clone(),
        agent_at_rest: ob_ws::at_rest(agent.as_deref()),
        agent,
        stray_files: deps.stray_files(&target.ws, &folders)?,
        open_proposals: if target.orphan {
            0
        } else {
            deps.open_proposals(&target.ws)
        },
        problems,
    })
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;
    use crate::cleanup_rounds::Ran;

    /// Answers git and `gh` reads from a table of (command prefix, answer).
    struct Fake {
        answers: Vec<(String, Ran)>,
        asked: RefCell<Vec<String>>,
    }

    impl Exec for Fake {
        fn run(&self, cmd: &[&str], _cwd: &Path) -> Ran {
            let line = cmd.join(" ");
            self.asked.borrow_mut().push(line.clone());

            self.answers
                .iter()
                .find(|(prefix, _ran)| line.contains(prefix.as_str()))
                .map_or_else(|| Ran::failed("not found"), |(_prefix, ran)| ran.clone())
        }
    }

    struct World {
        exec: Fake,
        tracker: Option<Tracker>,
        layers: Vec<(String, Option<u64>)>,
        leftover: Option<Vec<String>>,
    }

    impl RemoteDeps for World {
        fn exec(&self) -> &dyn Exec {
            &self.exec
        }

        fn tracker(&self, _repo: &str, _wt: &Path) -> Option<Tracker> {
            self.tracker.clone()
        }

        fn default_ref(&self, _repo: &str) -> Result<String, ReadError> {
            Ok("origin/main".to_owned())
        }

        fn stack_layers(&self, _repo: &str, _branch: Option<&str>) -> Vec<(String, Option<u64>)> {
            self.layers.clone()
        }

        fn pr_search_limit(&self) -> usize {
            30
        }

        fn leftover_commits(&self, _wt: &Path, _pr_head: &str) -> Option<Vec<String>> {
            self.leftover.clone()
        }
    }

    impl LocalDeps for World {
        fn agent(&self, _ws: &str) -> Option<String> {
            None
        }

        fn stray_files(&self, _ws: &str, _repos: &[String]) -> Result<Vec<String>, ReadError> {
            Ok(Vec::new())
        }

        fn open_proposals(&self, _ws: &str) -> usize {
            0
        }
    }

    fn git_answers(off_remote: &str) -> Vec<(String, Ran)> {
        vec![
            ("branch --show-current".to_owned(), Ran::ok("feat/x")),
            ("status --porcelain".to_owned(), Ran::ok("")),
            (
                "rev-list --count origin/main..HEAD".to_owned(),
                Ran::ok("2"),
            ),
            (
                "rev-list --count HEAD --not".to_owned(),
                Ran::ok(off_remote),
            ),
            ("rev-parse HEAD".to_owned(), Ran::ok("abc")),
            (
                "stash list".to_owned(),
                Ran::ok("On feat/x: one\nWIP on feat/x: two\nOn other: three"),
            ),
        ]
    }

    fn target() -> Target {
        Target {
            ws: "w1".to_owned(),
            topic: None,
            orphan: false,
            repos: vec![TargetRepo {
                repo: "app".to_owned(),
                wt: PathBuf::from("/root/w1/app"),
                claim: Claim {
                    branch: Some("feat/x".to_owned()),
                    pr: None,
                },
            }],
            mark: None,
            marked: None,
        }
    }

    fn world(mut answers: Vec<(String, Ran)>) -> World {
        answers.extend(git_answers("0"));

        World {
            exec: Fake {
                answers,
                asked: RefCell::new(Vec::new()),
            },
            tracker: None,
            layers: Vec::new(),
            leftover: Some(Vec::new()),
        }
    }

    #[test]
    fn local_facts_and_the_branch_pr_are_read() {
        let merged = r#"[{"number":5,"state":"closed","merged_at":"2026-01-01T00:00:00Z","head":{"ref":"feat/x"},"html_url":"u","title":"t"}]"#;
        let facts = gather_facts(
            &target(),
            &world(vec![("pulls?head=".to_owned(), Ran::ok(merged))]),
        )
        .expect("read");
        let repo = facts.repos.first().expect("repo");

        assert_eq!(
            (
                repo.ahead,
                repo.unpushed,
                repo.stashes,
                repo.pr.as_ref().map(|pr| (pr.number, pr.state))
            ),
            (2, false, 2, Some((5, PrState::Merged)))
        );
        assert_eq!(facts.problems, Vec::<String>::new());
    }

    #[rstest]
    #[case::only_repo(&["app"])]
    #[case::after_another_repo(&["alib", "app"])]
    fn a_workspace_whose_name_says_nothing_is_matched_by_its_topic(#[case] repos: &[&str]) {
        let mut titled = world(Vec::new());
        titled.tracker = Some(crate::cleanup_tracker::tests::tracker());
        let made_for = Target {
            topic: Some("item:app:12".to_owned()),
            repos: repos
                .iter()
                .map(|repo| TargetRepo {
                    repo: (*repo).to_owned(),
                    wt: PathBuf::from("/root/w1").join(repo),
                    claim: Claim::default(),
                })
                .collect(),
            ..target()
        };

        let facts = gather_facts(&made_for, &titled).expect("read");

        assert_eq!(facts.named.map(|fact| fact.id), Some("12".to_owned()));
    }

    #[test]
    fn a_failed_pr_read_is_a_problem_not_a_missing_pr() {
        let facts = gather_facts(&target(), &world(Vec::new())).expect("read");

        assert_eq!(
            facts.problems,
            vec!["PRs from feat/x could not be read: not found".to_owned()]
        );
    }

    #[test]
    fn unpushed_commits_inside_a_merged_pr_are_not_unpushed() {
        let mut answers = vec![
            (
                "commits/abc/pulls".to_owned(),
                Ran::ok(r#"[{"merged_at":"2026-01-01T00:00:00Z"}]"#),
            ),
            ("pulls?head=".to_owned(), Ran::ok("[]")),
            ("rev-list --count HEAD --not".to_owned(), Ran::ok("3")),
        ];
        answers.extend(git_answers("0"));
        let loose = World {
            exec: Fake {
                answers,
                asked: RefCell::new(Vec::new()),
            },
            tracker: None,
            layers: Vec::new(),
            leftover: Some(Vec::new()),
        };

        assert_eq!(
            gather_facts(&target(), &loose)
                .expect("read")
                .repos
                .first()
                .map(|repo| repo.unpushed),
            Some(false)
        );
    }

    #[rstest]
    #[case::adds_nothing(Some(Vec::new()), false, Vec::new())]
    #[case::pushed_after_the_merge(
        Some(vec!["7a1f4d7 fix".to_owned()]),
        true,
        vec!["7a1f4d7 fix".to_owned()]
    )]
    #[case::unreadable(None, true, Vec::new())]
    fn a_merged_pr_is_judged_by_what_head_adds_to_it(
        #[case] left: Option<Vec<String>>,
        #[case] unpushed: bool,
        #[case] names: Vec<String>,
    ) {
        let merged = r#"[{"number":5,"state":"closed","merged_at":"2026-01-01T00:00:00Z","head":{"ref":"feat/x","sha":"def"}}]"#;
        let mut pushed = world(vec![
            ("pulls?head=".to_owned(), Ran::ok(merged)),
            ("commits/abc/pulls".to_owned(), Ran::ok("[]")),
        ]);
        pushed.leftover = left;

        let facts = gather_facts(&target(), &pushed).expect("read");

        assert_eq!(
            facts
                .repos
                .first()
                .map(|repo| (repo.unpushed, repo.leftover.clone())),
            Some((unpushed, names))
        );
    }

    #[test]
    fn a_git_failure_reads_as_unpushed_work() {
        let broken = World {
            exec: Fake {
                answers: vec![("pulls?head=".to_owned(), Ran::ok("[]"))],
                asked: RefCell::new(Vec::new()),
            },
            tracker: None,
            layers: Vec::new(),
            leftover: Some(Vec::new()),
        };
        let facts = gather_facts(&target(), &broken).expect("read");

        assert_eq!(
            (
                facts.repos.first().map(|repo| (repo.ahead, repo.unpushed)),
                facts.problems.len()
            ),
            (Some((1, true)), 1)
        );
    }

    #[rstest]
    #[case::merged_by_branch("abc", StackState::Merged)]
    #[case::newer_work_on_the_branch("def", StackState::Unfinished)]
    fn a_layer_with_no_recorded_pr_is_read_by_its_branch(
        #[case] tip: &str,
        #[case] want: StackState,
    ) {
        let pulls = r#"[{"number":5,"state":"closed","merged_at":"2026-01-01T00:00:00Z","head":{"ref":"feat/x","sha":"abc"}}]"#;
        let mut stacked = world(vec![
            ("pulls?head=".to_owned(), Ran::ok(pulls)),
            ("for-each-ref".to_owned(), Ran::ok(tip)),
        ]);
        stacked.layers = vec![("feat/x".to_owned(), None), ("feat/y".to_owned(), None)];

        let facts = gather_facts(&target(), &stacked).expect("read");

        assert_eq!(facts.repos.first().map(|repo| repo.stack), Some(want));
    }

    #[rstest]
    #[case("fix 12 now", "12", true)]
    #[case("fix 123 now", "12", false)]
    #[case("ENG-12", "ENG-12", true)]
    #[case("xENG-12", "ENG-12", false)]
    fn a_title_names_an_item_by_whole_word(
        #[case] title: &str,
        #[case] id: &str,
        #[case] want: bool,
    ) {
        assert_eq!(names_item(title, id), want);
    }
}
