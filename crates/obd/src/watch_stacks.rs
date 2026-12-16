//! The stack and claim facts the watch tick asks the TS `watch effect` for.
//!
//! These are gh-stack catalogs (`src/stack.ts`
//! `localStacks`, `displayStacks`, `stackOf`, `stackBranches`, `cover`), the claim owner behind effect `holder`
//! (`holderOf` in `src/watch-run.ts`, `claimOwner` in `src/state.ts`, `holdings` in `src/commands.ts`) and the registered
//! repos' `owner/name` slugs (`slugOf`, `loadRepos`, `ownerRepo`).
//!
//! Catalog logic is a compact copy of `ob-cli`'s `stack.rs` (obd's fan-out ceiling keeps it from depending on that crate).
//! Unlike that copy it never defers to TypeScript: a catalog it cannot read is an `Err`, as TS throws.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

use ob_proto::state::State;
use regex::Regex;
use serde::Serialize;
use serde_json::Value;

/// How long a `git branch --show-current` may run.
const GIT_LIMIT: Duration = Duration::from_secs(5);

/// One branch of a stack and its PR.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Layer {
    pub branch: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pr: Option<u64>,
}

/// One gh-stack stack: its PR number, trunk and layers, bottom first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stack {
    pub number: Option<u64>,
    pub trunk: String,
    pub layers: Vec<Layer>,
}

/// One repo's entry of the facts `stacks` map.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StackFacts {
    pub display: Vec<Vec<String>>,
    pub local: Vec<Vec<Layer>>,
}

/// Branches, PRs and issues a claim covers.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Cover {
    pub branches: BTreeSet<String>,
    pub prs: BTreeSet<u64>,
    pub issues: BTreeSet<u64>,
}

impl Cover {
    /// `overlaps` of `src/stack.ts`.
    #[must_use]
    pub fn overlaps(&self, other: &Self) -> bool {
        !self.branches.is_disjoint(&other.branches)
            || !self.prs.is_disjoint(&other.prs)
            || !self.issues.is_disjoint(&other.issues)
    }
}

static ISSUE_BRANCH: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"^[a-z]+/([0-9]+)-[a-z]").ok());

/// `issueOf`: the issue a `<type>/<n>-<slug>` branch works on.
#[must_use]
pub fn issue_of(branch: &str) -> Option<u64> {
    ISSUE_BRANCH
        .as_ref()?
        .captures(branch)?
        .get(1)?
        .as_str()
        .parse()
        .ok()
}

/// `catalogPaths`: each live worktree's `gh-stack` catalog in name order, then the shared one. A worktree whose folder is
/// gone is left out; an unreadable `gitdir` keeps it. Only a missing `worktrees` folder means none.
fn catalog_paths(bare: &Path) -> Result<Vec<PathBuf>, String> {
    let admin = bare.join("worktrees");
    let mut names: Vec<String> = match std::fs::read_dir(&admin) {
        Ok(rd) => rd
            .map(|err| {
                err.map_err(|err| format!("{}: {err}", admin.display()))
                    .map(|err| err.file_name().to_string_lossy().into_owned())
            })
            .collect::<Result<_, _>>()?,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(err) => return Err(format!("{}: {err}", admin.display())),
    };
    names.sort();
    let mut paths: Vec<PathBuf> = names
        .iter()
        .filter(|writer| {
            let dir = admin.join(writer);

            // an absolute `gitdir` replaces the admin dir in `join`, a relative one (useRelativePaths) resolves against it
            std::fs::read_to_string(dir.join("gitdir"))
                .map_or(true, |group| dir.join(group.trim()).exists())
        })
        .map(|writer| admin.join(writer).join("gh-stack"))
        .collect();
    paths.push(bare.join("gh-stack"));

    Ok(paths)
}

/// `readCatalog`: a missing file has no stacks, any other failure is an error.
fn read_catalog(path: &Path) -> Result<Vec<Stack>, String> {
    let text = match std::fs::read_to_string(path) {
        Ok(ticket) => ticket,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => return Err(format!("{}: {err}", path.display())),
    };
    parse_catalog(&text).map_err(|err| format!("{}: {err}", path.display()))
}

fn parse_catalog(text: &str) -> Result<Vec<Stack>, String> {
    let file: Value = serde_json::from_str(text).map_err(|err| err.to_string())?;
    match file.get("stacks") {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(first)) => first.iter().map(parse_stack).collect(),
        Some(_) => Err("stacks is not a list".to_owned()),
    }
}

fn parse_stack(text_s: &Value) -> Result<Stack, String> {
    // `s.number || undefined`: 0 reads as unset
    let number = match text_s.get("number") {
        None | Some(Value::Null) => None,
        Some(value) => value.as_u64().filter(|count| *count != 0).map_or_else(
            || {
                if value.as_u64() == Some(0) {
                    Ok(None)
                } else {
                    Err("stack number is not a count".to_owned())
                }
            },
            |count| Ok(Some(count)),
        )?,
    };
    let trunk = match text_s.get("trunk").and_then(|ticket| ticket.get("branch")) {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(second)) => second.clone(),
        Some(_) => return Err("trunk branch is not text".to_owned()),
    };
    let layers = match text_s.get("branches") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(first)) => first.iter().map(parse_layer).collect::<Result<_, _>>()?,
        Some(_) => return Err("branches is not a list".to_owned()),
    };

    Ok(Stack {
        number,
        trunk,
        layers,
    })
}

fn parse_layer(second: &Value) -> Result<Layer, String> {
    let branch = second
        .get("branch")
        .and_then(Value::as_str)
        .ok_or_else(|| "a layer has no branch name".to_owned())?
        .to_owned();
    let pr = match second
        .get("pullRequest")
        .and_then(|pred| pred.get("number"))
    {
        None | Some(Value::Null) => None,
        Some(value) => Some(
            value
                .as_u64()
                .ok_or_else(|| "a layer's PR is not a count".to_owned())?,
        ),
    };

    Ok(Layer { branch, pr })
}

/// Bad worktree catalogs already logged, so a tick does not repeat the line.
static LOGGED_BAD: LazyLock<Mutex<BTreeSet<String>>> =
    LazyLock::new(|| Mutex::new(BTreeSet::new()));

/// `readWorktreeCatalog`: a worktree catalog that cannot be read is skipped and logged once.
fn read_worktree_catalog(path: &Path) -> Vec<Stack> {
    read_catalog(path).unwrap_or_else(|err| {
        let line = format!("skipped gh-stack catalog {}: {err}", path.display());
        if let Ok(mut seen) = LOGGED_BAD.lock()
            && seen.insert(line.clone())
        {
            tracing::warn!("{line}");
        }

        Vec::new()
    })
}

/// `stacksIn`: every catalog of `bare`, a stack listed twice once (the first in catalog order). The shared catalog
/// always errors when bad; a worktree catalog goes through `worktree`.
fn stacks_in(
    bare: &Path,
    worktree: fn(&Path) -> Result<Vec<Stack>, String>,
) -> Result<Vec<Stack>, String> {
    let shared = bare.join("gh-stack");
    let mut all = Vec::new();
    for pred in catalog_paths(bare)? {
        all.extend(if pred == shared {
            read_catalog(&pred)?
        } else {
            worktree(&pred)?
        });
    }
    let key = |text_s: &Stack| {
        text_s
            .layers
            .iter()
            .map(|left| left.branch.as_str())
            .collect::<Vec<_>>()
            .join("\0")
    };
    let mut seen = BTreeSet::new();

    Ok(all
        .into_iter()
        .filter(|text_s| seen.insert(key(text_s)))
        .collect())
}

/// `localStacks`: for claim checks, any unreadable catalog is an error so a claim never fails open.
///
/// # Errors
///
/// Returns `Err` when a catalog of the repo cannot be listed or read.
pub fn local_stacks(root: &Path, repo: &str) -> Result<Vec<Stack>, String> {
    stacks_in(&bare_path(root, repo), read_catalog)
}

/// `displayStacks`: an unreadable worktree catalog is skipped and logged.
///
/// # Errors
///
/// Returns `Err` when the catalogs of the repo cannot be listed.
pub fn display_stacks(root: &Path, repo: &str) -> Result<Vec<Stack>, String> {
    stacks_in(&bare_path(root, repo), |pred| {
        Ok(read_worktree_catalog(pred))
    })
}

/// `barePath`: `<root>/.bare/<repo>.git`.
#[must_use]
pub fn bare_path(root: &Path, repo: &str) -> PathBuf {
    root.join(".bare").join(format!("{repo}.git"))
}

/// `stackOf`: the stack with `branch` as a layer (the trunk is not one).
#[must_use]
pub fn stack_of<'a>(stacks: &'a [Stack], branch: &str) -> Option<&'a Stack> {
    if branch.is_empty() {
        return None;
    }

    stacks
        .iter()
        .find(|text_s| text_s.layers.iter().any(|left| left.branch == branch))
}

/// `stackBranches`: the branches of the multi-layer stack `branch` sits in; none when it is in no stack or the
/// catalogs cannot be read.
#[must_use]
pub fn stack_branches(root: &Path, repo: &str, branch: &str) -> Vec<String> {
    let Ok(stacks) = display_stacks(root, repo) else {
        return Vec::new();
    };
    let layers = stack_of(&stacks, branch).map_or(&[][..], |text_s| &text_s.layers[..]);

    if layers.len() > 1 {
        layers.iter().map(|left| left.branch.clone()).collect()
    } else {
        Vec::new()
    }
}

/// `cover`: the branches, PRs and issues of `branches`/`prs`, widened to every layer of any stack they touch. A
/// `None`, an empty branch and a PR of 0 add nothing, as the falsy checks of TS do.
#[must_use]
pub fn cover(stacks: &[Stack], branches: &[Option<&str>], prs: &[Option<u64>]) -> Cover {
    let mut ch = Cover::default();
    let add = |ch: &mut Cover, second: Option<&str>, pr: Option<u64>| {
        if let Some(second) = second.filter(|second| !second.is_empty()) {
            ch.branches.insert(second.to_owned());
            if let Some(idx) = issue_of(second).filter(|idx| *idx != 0) {
                ch.issues.insert(idx);
            }
        }
        if let Some(pr) = pr.filter(|pred| *pred != 0) {
            ch.prs.insert(pr);
        }
    };

    for pr in prs {
        add(&mut ch, None, *pr);
    }
    for second in branches.iter().flatten() {
        add(&mut ch, Some(second), None);
        // every stack holding `b`, not only the first
        for text_s in stacks
            .iter()
            .filter(|text_s| text_s.layers.iter().any(|left| left.branch == *second))
        {
            for left in &text_s.layers {
                add(&mut ch, Some(&left.branch), left.pr);
            }
        }
    }
    for text_s in stacks {
        if text_s
            .layers
            .iter()
            .any(|left| left.pr.is_some_and(|pred| ch.prs.contains(&pred)))
        {
            for left in &text_s.layers {
                add(&mut ch, Some(&left.branch), left.pr);
            }
        }
    }

    ch
}

/// `stacks` of `watchFacts`: for each repo, the display and local stacks. A repo whose catalogs cannot be read has no
/// entry (TS catches the throw), whichever of the two reads fails.
#[must_use]
pub fn stack_facts<'a>(
    root: &Path,
    repos: impl IntoIterator<Item = &'a str>,
) -> BTreeMap<String, StackFacts> {
    repos
        .into_iter()
        .filter_map(|repo| {
            let display = display_stacks(root, repo).ok()?;
            let local = local_stacks(root, repo).ok()?;

            Some((
                repo.to_owned(),
                StackFacts {
                    display: display
                        .iter()
                        .map(|text_s| {
                            text_s
                                .layers
                                .iter()
                                .map(|left| left.branch.clone())
                                .collect()
                        })
                        .collect(),
                    local: local.into_iter().map(|text_s| text_s.layers).collect(),
                },
            ))
        })
        .collect()
}

/// `<root>/<ws>/<repo>`, `worktreePath`.
#[must_use]
pub fn worktree_path(root: &Path, ws: &str, repo: &str) -> PathBuf {
    root.join(ws).join(repo)
}

/// `git.currentBranch`: the branch checked out in `wt`; none for a missing folder, a detached HEAD or a git failure.
#[must_use]
pub fn current_branch(wt: &Path) -> Option<String> {
    if !wt.exists() {
        return None;
    }
    let mut child = Command::new("git")
        .arg("-C")
        .arg(wt)
        .args(["branch", "--show-current"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    ob_spawn::wait_within(&mut child, GIT_LIMIT)?;
    let mut out = String::new();
    // a branch name is far under the pipe size, so the finished child's output is all there
    child.stdout.take()?.read_to_string(&mut out).ok()?;

    // `run` hands stdout back even on a failing exit; a failing git prints nothing there
    Some(out.trim().to_owned()).filter(|second| !second.is_empty())
}

/// `holderOf`: the workspace whose claim overlaps a layer, widened by its stacks.
///
/// `claimOwner` with `self` = "" and `holdings` as `coverOf`, the body of `holderOf`: the workspace whose claim on
/// `repo` overlaps `branch`/`pr` widened by `stacks`. `head_of(ws)` is the branch checked out in that workspace's
/// worktree of `repo`. Workspaces are tried in name order (`State.workspaces` is a `BTreeMap`; TS used insertion order).
pub fn holder_of(
    state: &State,
    repo: &str,
    layer: &Layer,
    stacks: &[Stack],
    head_of: &dyn Fn(&str) -> Option<String>,
) -> Option<String> {
    let want = cover(stacks, &[Some(layer.branch.as_str())], &[layer.pr]);

    state.workspaces.iter().find_map(|(ws, writer)| {
        let ch = writer.repos.get(repo)?;
        let checked_out = head_of(ws);
        let held = cover(
            stacks,
            &[ch.branch.as_deref(), checked_out.as_deref()],
            &[ch.pr],
        );

        held.overlaps(&want).then(|| ws.clone())
    })
}

/// Effect `holder` end to end: `localStacks` (an error when a catalog is bad, as TS throws) then `holderOf` with each
/// claimant's real worktree head.
///
/// # Errors
///
/// Returns `Err` when a stack catalog of the repo cannot be read.
pub fn holder(
    root: &Path,
    state: &State,
    repo: &str,
    branch: &str,
    pr: Option<u64>,
) -> Result<Option<String>, String> {
    let stacks = local_stacks(root, repo)?;

    let layer = Layer {
        branch: branch.to_owned(),
        pr,
    };

    Ok(holder_of(state, repo, &layer, &stacks, &|ws| {
        current_branch(&worktree_path(root, ws, repo))
    }))
}

static GITHUB_REMOTE: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"github\.com[:/]([^/\s]+)/([^/\s]+?)(?:\.git)?/?$").ok());

/// `ownerRepo` of `src/repo-slug.ts`: `owner/name` of a GitHub remote URL, none for any other host.
#[must_use]
pub fn owner_repo(url: &str) -> Option<String> {
    let caps = GITHUB_REMOTE.as_ref()?.captures(url)?;

    Some(format!(
        "{}/{}",
        caps.get(1)?.as_str(),
        caps.get(2)?.as_str()
    ))
}

/// `repos` of `watchFacts`: every registered repo and its `slugOf`.
///
/// The repos are in `repos.toml` under `root` (none when the file is missing), each with its
/// `slugOf` (null for a non-GitHub url). An error where `loadRepos` fails: a file that is not TOML, or a repo with no url.
///
/// # Errors
///
/// Returns `Err` when `repos.toml` cannot be read or parsed, or a repo has no url.
pub fn repo_slugs(root: &Path) -> Result<BTreeMap<String, Option<String>>, String> {
    let path = root.join("repos.toml");
    let text = match std::fs::read_to_string(&path) {
        Ok(ticket) => ticket,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(BTreeMap::new()),
        Err(err) => return Err(format!("{}: {err}", path.display())),
    };

    slugs_of(&text)
}

fn slugs_of(text: &str) -> Result<BTreeMap<String, Option<String>>, String> {
    let data: toml::Table = toml::from_str(text).map_err(|err| format!("repos.toml: {err}"))?;
    let Some(toml::Value::Table(repos)) = data.get("repos") else {
        return Ok(BTreeMap::new());
    };

    repos
        .iter()
        .map(|(name, spec)| {
            let url = spec
                .as_table()
                .and_then(|ticket| ticket.get("url"))
                .and_then(toml::Value::as_str)
                .filter(|unit| !unit.is_empty())
                .ok_or_else(|| format!("repos.toml: repos.{name} has no url"))?;

            Ok((name.clone(), owner_repo(url)))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    fn write(path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn layer(branch: &str, pr: Option<u64>) -> Layer {
        Layer {
            branch: branch.to_owned(),
            pr,
        }
    }

    fn stack(layers: &[(&str, Option<u64>)]) -> Stack {
        Stack {
            number: None,
            trunk: "main".to_owned(),
            layers: layers
                .iter()
                .map(|(second, pred)| layer(second, *pred))
                .collect(),
        }
    }

    const CATALOG: &str = r#"{"stacks":[{"number":7,"trunk":{"branch":"main"},"branches":[{"branch":"a","pullRequest":{"number":1}},{"branch":"b"}]}]}"#;

    /// A bare repo `app` under a fresh root with the given shared catalog.
    fn root_with(shared: Option<&str>) -> tempfile::TempDir {
        let root = tempfile::tempdir().unwrap();
        let bare = bare_path(root.path(), "app");
        std::fs::create_dir_all(&bare).unwrap();
        if let Some(text_s) = shared {
            write(&bare.join("gh-stack"), text_s);
        }

        root
    }

    #[test]
    fn a_catalog_reads_into_stacks() {
        let root = root_with(Some(CATALOG));
        let got = local_stacks(root.path(), "app").unwrap();

        assert_eq!(
            got,
            vec![Stack {
                number: Some(7),
                trunk: "main".to_owned(),
                layers: vec![layer("a", Some(1)), layer("b", None)],
            }]
        );
    }

    #[test]
    fn no_bare_repo_or_catalog_means_no_stacks() {
        let root = tempfile::tempdir().unwrap();

        assert_eq!(local_stacks(root.path(), "app").unwrap(), vec![]);
        assert_eq!(display_stacks(root.path(), "app").unwrap(), vec![]);
    }

    #[rstest]
    #[case::bad_json("{")]
    #[case::stacks_not_a_list(r#"{"stacks":{}}"#)]
    #[case::layer_without_branch(r#"{"stacks":[{"branches":[{}]}]}"#)]
    fn a_bad_shared_catalog_always_errors(#[case] text: &str) {
        let root = root_with(Some(text));

        assert!(local_stacks(root.path(), "app").is_err());
        assert!(display_stacks(root.path(), "app").is_err());
    }

    #[test]
    fn a_bad_worktree_catalog_is_skipped_for_display_only() {
        let root = root_with(Some(CATALOG));
        let bare = bare_path(root.path(), "app");
        write(&bare.join("worktrees/w1/gh-stack"), "{");

        assert!(local_stacks(root.path(), "app").is_err());
        assert_eq!(display_stacks(root.path(), "app").unwrap().len(), 1);
        assert_eq!(
            stack_facts(root.path(), ["app"]).len(),
            0,
            "any bad catalog drops the repo"
        );
    }

    #[test]
    fn a_stack_in_two_catalogs_appears_once_and_a_gone_worktree_claims_nothing() {
        let root = root_with(Some(CATALOG));
        let bare = bare_path(root.path(), "app");
        write(&bare.join("worktrees/live/gh-stack"), CATALOG);
        write(&bare.join("worktrees/live/gitdir"), "relative-dir");
        std::fs::create_dir_all(bare.join("worktrees/live/relative-dir")).unwrap();
        write(
            &bare.join("worktrees/gone/gh-stack"),
            r#"{"stacks":[{"branches":[{"branch":"z"}]}]}"#,
        );
        write(
            &bare.join("worktrees/gone/gitdir"),
            "/nonexistent/folder/.git",
        );

        let got = local_stacks(root.path(), "app").unwrap();

        assert_eq!(got.len(), 1);
        assert_eq!(
            stack_branches(root.path(), "app", "a"),
            vec!["a".to_owned(), "b".to_owned()]
        );
        assert_eq!(
            stack_branches(root.path(), "app", "z"),
            Vec::<String>::new()
        );
    }

    #[test]
    fn facts_have_the_json_shape_of_the_ts_snapshot() {
        let root = root_with(Some(CATALOG));
        let facts = stack_facts(root.path(), ["app", "unclaimed-but-missing"]);

        assert_eq!(
            serde_json::to_string(&facts).unwrap(),
            r#"{"app":{"display":[["a","b"]],"local":[[{"branch":"a","pr":1},{"branch":"b"}]]},"unclaimed-but-missing":{"display":[],"local":[]}}"#
        );
    }

    #[rstest]
    #[case::solo_stack(&[("a", Some(1))], "")]
    #[case::two_layers(&[("a", Some(1)), ("b", None)], "a,b")]
    fn a_stack_of_one_layer_has_no_branches(
        #[case] layers: &[(&str, Option<u64>)],
        #[case] want: &str,
    ) {
        let text_s = stack(layers);
        let got = stack_of(std::slice::from_ref(&text_s), "a").unwrap();

        assert_eq!(
            if got.layers.len() > 1 {
                got.layers
                    .iter()
                    .map(|left| left.branch.as_str())
                    .collect::<Vec<_>>()
                    .join(",")
            } else {
                String::new()
            },
            want
        );
        assert!(stack_of(std::slice::from_ref(&text_s), "").is_none());
    }

    #[rstest]
    #[case("feat/383-iwr", Some(383))]
    #[case("fix/12-x", Some(12))]
    #[case("task/rest-665", None)]
    #[case("feat/383", None)]
    #[case("Feat/1-a", None)]
    fn issue_of_reads_the_number_after_the_type(#[case] branch: &str, #[case] want: Option<u64>) {
        assert_eq!(issue_of(branch), want);
    }

    #[test]
    fn cover_widens_to_every_layer_of_a_touched_stack_and_by_pr() {
        let stacks = [
            stack(&[("feat/1-a", Some(10)), ("feat/2-b", Some(11))]),
            stack(&[("x", Some(20)), ("y", Some(21))]),
        ];

        let by_branch = cover(&stacks, &[Some("feat/2-b")], &[]);
        assert_eq!(
            by_branch.branches,
            BTreeSet::from(["feat/1-a".to_owned(), "feat/2-b".to_owned()])
        );
        assert_eq!(by_branch.prs, BTreeSet::from([10, 11]));
        assert_eq!(by_branch.issues, BTreeSet::from([1, 2]));

        let by_pr = cover(&stacks, &[None], &[Some(21), Some(0), None]);
        assert_eq!(
            by_pr.branches,
            BTreeSet::from(["x".to_owned(), "y".to_owned()])
        );
        assert_eq!(by_pr.prs, BTreeSet::from([20, 21]));
    }

    fn state_of(claims: &[(&str, &str, Option<&str>, Option<u64>)]) -> State {
        let mut workspaces = serde_json::Map::new();
        for (ws, repo, branch, pr) in claims {
            let mut claim = serde_json::Map::new();
            if let Some(second) = branch {
                claim.insert("branch".into(), (*second).into());
            }
            if let Some(pred) = pr {
                claim.insert("pr".into(), (*pred).into());
            }
            let writer = workspaces
                .entry((*ws).to_owned())
                .or_insert_with(|| serde_json::json!({"repos": {}}));
            writer["repos"][*repo] = Value::Object(claim);
        }

        serde_json::from_value(serde_json::json!({"version": 1, "workspaces": workspaces})).unwrap()
    }

    #[rstest]
    #[case::same_branch("feat/9-a", None, Some("ws1"))]
    #[case::same_pr("other", Some(5), Some("ws1"))]
    #[case::same_issue_other_branch("feat/9-b", None, Some("ws1"))]
    #[case::stack_layer("layer-b", None, Some("ws3"))]
    #[case::worktree_head("moved", None, Some("ws2"))]
    #[case::nobody("unrelated", None, None)]
    fn the_holder_is_the_first_overlapping_claim(
        #[case] branch: &str,
        #[case] pr: Option<u64>,
        #[case] want: Option<&str>,
    ) {
        let state = state_of(&[
            ("ws1", "app", Some("feat/9-a"), Some(5)),
            ("ws1", "other-repo", Some("unrelated"), None),
            ("ws2", "app", Some("task/x"), None),
            ("ws3", "app", Some("layer-a"), None),
        ]);
        let stacks = [stack(&[("layer-a", None), ("layer-b", None)])];
        let head = |ws: &str| (ws == "ws2").then(|| "moved".to_owned());
        let layer = Layer {
            branch: branch.to_owned(),
            pr,
        };
        let got = holder_of(&state, "app", &layer, &stacks, &head);

        assert_eq!(got.as_deref(), want);
    }

    #[test]
    fn the_holder_of_a_repo_nobody_claimed_is_none() {
        let state = state_of(&[("ws1", "app", Some("a"), None)]);

        let layer = Layer {
            branch: "a".to_owned(),
            pr: None,
        };

        assert_eq!(holder_of(&state, "nope", &layer, &[], &|_| None), None);
    }

    #[test]
    fn a_missing_worktree_has_no_head() {
        assert_eq!(current_branch(Path::new("/nonexistent/worktree")), None);
    }

    #[test]
    fn the_holder_reads_stacks_from_disk_and_fails_on_a_bad_catalog() {
        let state = state_of(&[("ws1", "app", Some("a"), None)]);
        let good = root_with(Some(CATALOG));
        let bad = root_with(Some("{"));

        assert_eq!(
            holder(good.path(), &state, "app", "b", None)
                .unwrap()
                .as_deref(),
            Some("ws1")
        );
        assert!(holder(bad.path(), &state, "app", "b", None).is_err());
    }

    #[rstest]
    #[case("git@github.com:Acme/Widget.git", Some("Acme/Widget"))]
    #[case("https://github.com/acme/widget/", Some("acme/widget"))]
    #[case("https://github.com/acme/widget", Some("acme/widget"))]
    #[case("https://gitlab.com/acme/widget", None)]
    #[case("git@github.com:acme/widget.git extra", None)]
    fn owner_repo_reads_github_remotes(#[case] url: &str, #[case] want: Option<&str>) {
        assert_eq!(owner_repo(url).as_deref(), want);
    }

    #[test]
    fn slugs_cover_every_registered_repo_and_null_for_other_hosts() {
        let root = tempfile::tempdir().unwrap();
        assert_eq!(repo_slugs(root.path()).unwrap(), BTreeMap::new());

        write(
            &root.path().join("repos.toml"),
            "[repos.a]\nurl = \"git@github.com:Acme/A.git\"\n[repos.b]\nurl = \"https://example.com/b\"\ndefault_branch = \"dev\"\n",
        );

        assert_eq!(
            repo_slugs(root.path()).unwrap(),
            BTreeMap::from([
                ("a".to_owned(), Some("Acme/A".to_owned())),
                ("b".to_owned(), None)
            ])
        );
    }

    #[rstest]
    #[case::no_url("[repos.a]\ndefault_branch = \"x\"\n")]
    #[case::empty_url("[repos.a]\nurl = \"\"\n")]
    #[case::not_toml("[repos")]
    fn a_registry_loadrepos_rejects_is_an_error(#[case] text: &str) {
        assert!(slugs_of(text).is_err());
    }
}
