//! The branch `start` puts an item on, and the workspace that already holds it .

use std::path::Path;
use std::process::Command;
use std::time::Duration;

use ob_git::RepoSpec;
use ob_spawn::capture;
use serde_json::{Map, Value};

use crate::order::is_removing;

/// How long a git or gh call may run: `RUN_TIMEOUT_MS` of `src/util.ts`.
const LIMIT: Duration = Duration::from_mins(15);

/// `branch.unique`: stamp a proposed branch name only on a collision (the default), on every proposal, or never.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Unique {
    Collision,
    Always,
    Never,
}

impl Unique {
    /// The mode the resolved config names; the default for anything else.
    pub(crate) fn of(config: &Value) -> Self {
        match config
            .get("branch")
            .and_then(|branch| branch.get("unique"))
            .and_then(Value::as_str)
        {
            Some("always") => Self::Always,
            Some("never") => Self::Never,
            Some(_) | None => Self::Collision,
        }
    }
}

/// What is known about the deterministic branch name of an item.
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent facts, read together"
)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct BranchFacts {
    /// The branch exists locally or on origin.
    pub(crate) exists: bool,
    pub(crate) open_pr: bool,
    pub(crate) merged_pr: bool,
    /// A workspace holds it.
    pub(crate) claimed: bool,
    /// Commits it holds that the default branch lacks; none when git cannot tell.
    pub(crate) ahead: Option<u64>,
}

/// An item's live branch: an open PR, a claim, or commits ahead of the default branch that no merged PR already took.
const fn is_live(facts: &BranchFacts) -> bool {
    if facts.open_pr || facts.claimed {
        return true;
    }

    if !facts.exists || facts.merged_pr {
        return false;
    }

    match facts.ahead {
        None => true,
        Some(count) => count > 0,
    }
}

/// Whether the proposal gets a stamp. `force` is `start --unique`.
pub(crate) const fn needs_stamp(mode: Unique, facts: &BranchFacts, force: bool) -> bool {
    if force {
        return true;
    }

    match mode {
        Unique::Always => true,
        Unique::Never => false,
        Unique::Collision => facts.exists && !is_live(facts),
    }
}

/// Whether the plain branch name gets a stamp. Facts are read (through `facts`) only when they can matter: not under `never`, and not for a
/// name a workspace already holds.
pub(crate) fn wants_stamp(
    mode: Unique,
    force: bool,
    holder: Option<&str>,
    facts: impl FnOnce() -> BranchFacts,
) -> bool {
    if mode == Unique::Never && !force {
        return false;
    }

    if !force && holder.is_some() {
        return false;
    }

    needs_stamp(mode, &facts(), force)
}

/// The workspace, if any, whose claim on `repo` is the item `branch` names; a workspace being removed does not count. `id_of` is the
/// provider's `idFromBranch`: empty for a branch that names no item.
pub(crate) fn workspace_of(
    state: &Value,
    (repo, branch): (&str, &str),
    now_ms: u64,
    id_of: &dyn Fn(&str) -> String,
) -> Option<String> {
    let id = id_of(branch);
    let all = state.get("workspaces").and_then(Value::as_object)?;

    all.iter().find_map(|(ws, record)| {
        let record = record.as_object()?;
        let held = claimed_branch(record, repo)?;
        let same = held == branch || (!id.is_empty() && id_of(held) == id);

        (same && !is_removing(record, now_ms)).then(|| ws.clone())
    })
}

/// The branch `record` claims in `repo`, none for no claim or one with no branch.
fn claimed_branch<'record>(
    record: &'record Map<String, Value>,
    repo: &str,
) -> Option<&'record str> {
    record
        .get("repos")?
        .get(repo)?
        .get("branch")?
        .as_str()
        .filter(|text| !text.is_empty())
}

/// What a git or gh read needs: where it runs and the `PATH` it finds `gh` on.
pub(crate) struct Probe<'probe> {
    pub(crate) var: &'probe dyn Fn(&str) -> Option<String>,
    pub(crate) bare: &'probe Path,
}

impl Probe<'_> {
    fn run(&self, program: &str, args: &[&str]) -> Option<ob_spawn::Captured> {
        let mut command = Command::new(program);

        command.args(args);

        if let Some(path) = (self.var)("PATH") {
            command.env("PATH", path);
        }

        capture(&mut command, LIMIT).ok()
    }

    fn git(&self, args: &[&str]) -> Option<ob_spawn::Captured> {
        let bare = self.bare.to_string_lossy().into_owned();
        let mut full = vec!["-C", bare.as_str()];

        full.extend_from_slice(args);

        self.run("git", &full)
    }

    /// `ref_name` exists in the bare clone.
    pub(crate) fn has_ref(&self, ref_name: &str) -> bool {
        self.git(&["show-ref", "--verify", "--quiet", ref_name])
            .is_some_and(|done| done.success)
    }

    /// Whether `gh` lists a PR of `branch` in `state`. An unreadable answer counts as a PR, so a failed `gh` keeps the plain name
    /// instead of stamping a live branch; a repo with no GitHub slug has none.
    fn has_pr(&self, slug: Option<&str>, branch: &str, state: &str) -> bool {
        let Some(slug) = slug else {
            return false;
        };
        let listed = self.run(
            "gh",
            &[
                "pr", "list", "-R", slug, "--head", branch, "--state", state, "--json", "number",
                "--limit", "1",
            ],
        );

        listed.is_none_or(|done| !done.success || !(done.stdout.is_empty() || done.stdout == "[]"))
    }

    /// The facts about `branch` in `spec`: refs and commits ahead of `default` in the bare clone, PRs from `gh`, claims from `state`.
    pub(crate) fn facts(
        &self,
        spec: &RepoSpec,
        default: &str,
        branch: &str,
        state: &Value,
    ) -> BranchFacts {
        let remote = self.has_ref(&format!("refs/remotes/origin/{branch}"));
        let exists = remote || self.has_ref(&format!("refs/heads/{branch}"));
        let slug = owner_repo(&spec.url);
        let ahead = if exists {
            let tip = if remote {
                format!("origin/{branch}")
            } else {
                branch.to_owned()
            };

            self.git(&["rev-list", "--count", &format!("origin/{default}..{tip}")])
                .filter(|done| {
                    done.success
                        && !done.stdout.is_empty()
                        && done.stdout.bytes().all(|byte| byte.is_ascii_digit())
                })
                .and_then(|done| done.stdout.parse().ok())
        } else {
            None
        };
        let claimed = state
            .get("workspaces")
            .and_then(Value::as_object)
            .is_some_and(|all| {
                all.values().any(|record| {
                    record
                        .as_object()
                        .is_some_and(|held| claimed_branch(held, &spec.name) == Some(branch))
                })
            });

        BranchFacts {
            exists,
            open_pr: exists && self.has_pr(slug.as_deref(), branch, "open"),
            merged_pr: exists && self.has_pr(slug.as_deref(), branch, "merged"),
            claimed,
            ahead,
        }
    }
}

/// `owner/repo` of a GitHub remote url (`ownerRepo` of `src/repo-slug.ts`).
pub(crate) fn owner_repo(url: &str) -> Option<String> {
    let mut from = 0;

    while let Some(found) = url.get(from..)?.find("github.com") {
        let after = from
            .saturating_add(found)
            .saturating_add("github.com".len());

        from = after;
        let Some(rest) = url
            .get(after..)
            .and_then(|tail| tail.strip_prefix([':', '/']))
        else {
            continue;
        };
        let Some((owner, tail)) = rest.split_once('/') else {
            continue;
        };
        let tail = tail.strip_suffix('/').unwrap_or(tail);
        let name = tail.strip_suffix(".git").unwrap_or(tail);
        let plain = |text: &str| {
            !text.is_empty() && !text.contains('/') && !text.contains(char::is_whitespace)
        };

        if plain(owner) && plain(name) {
            return Some(format!("{owner}/{name}"));
        }
    }

    None
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use serde_json::{Value, json};

    use super::{BranchFacts, Unique, needs_stamp, owner_repo, wants_stamp, workspace_of};

    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "a table row reads best flat"
    )]
    const fn facts(
        exists: bool,
        open_pr: bool,
        merged_pr: bool,
        claimed: bool,
        ahead: Option<u64>,
    ) -> BranchFacts {
        BranchFacts {
            exists,
            open_pr,
            merged_pr,
            claimed,
            ahead,
        }
    }

    #[rstest]
    #[case::free_name(
        Unique::Collision,
        facts(false, false, false, false, None),
        false,
        false
    )]
    #[case::dead_branch_collides(
        Unique::Collision,
        facts(true, false, false, false, Some(0)),
        false,
        true
    )]
    #[case::merged_collides(
        Unique::Collision,
        facts(true, false, true, false, Some(4)),
        false,
        true
    )]
    #[case::open_pr_is_live(
        Unique::Collision,
        facts(true, true, false, false, Some(0)),
        false,
        false
    )]
    #[case::claimed_is_live(
        Unique::Collision,
        facts(true, false, false, true, Some(0)),
        false,
        false
    )]
    #[case::commits_ahead_are_live(
        Unique::Collision,
        facts(true, false, false, false, Some(2)),
        false,
        false
    )]
    #[case::unknown_ahead_is_live(
        Unique::Collision,
        facts(true, false, false, false, None),
        false,
        false
    )]
    #[case::always(Unique::Always, facts(false, false, false, false, None), false, true)]
    #[case::never_ignores_a_collision(
        Unique::Never,
        facts(true, false, false, false, Some(0)),
        false,
        false
    )]
    #[case::unique_flag_forces(Unique::Never, facts(false, false, false, false, None), true, true)]
    fn a_stamp_is_for_a_dead_branch_of_the_same_name(
        #[case] mode: Unique,
        #[case] seen: BranchFacts,
        #[case] force: bool,
        #[case] want: bool,
    ) {
        assert_eq!(needs_stamp(mode, &seen, force), want);
    }

    #[test]
    fn facts_are_not_read_when_they_cannot_matter() {
        let dead = facts(true, false, false, false, Some(0));
        let read = Cell::new(false);
        let watched = || {
            read.set(true);
            dead
        };

        assert!(!wants_stamp(Unique::Never, false, None, watched));
        assert!(!wants_stamp(Unique::Collision, false, Some("w1"), watched));
        assert!(!read.get());
        assert!(wants_stamp(Unique::Collision, false, None, watched));
        assert!(wants_stamp(Unique::Collision, true, Some("w1"), watched));
    }

    fn id_of(branch: &str) -> String {
        branch
            .split('-')
            .next()
            .filter(|head| head.parse::<u64>().is_ok())
            .unwrap_or_default()
            .to_owned()
    }

    fn state() -> Value {
        json!({"workspaces": {
            "w1": {"repos": {"app": {"branch": "5-fix"}}},
            "w2": {"repos": {"app": {"branch": "6-other"}, "lib": {"branch": "7-x"}}},
            "w3": {"repos": {"app": {}}},
            "w4": {"repos": {"app": {"branch": "8-gone"}}, "removing": {"since": "2027-01-15T08:00:00.000Z"}}
        }})
    }

    #[rstest]
    #[case::same_branch("app", "5-fix", Some("w1"))]
    #[case::same_item_other_title("app", "5-fix-renamed", Some("w1"))]
    #[case::stamped_branch_is_the_same_item("app", "6-other-0abc12", Some("w2"))]
    #[case::other_repo("lib", "5-fix", None)]
    #[case::no_claim_branch("app", "task/spike", None)]
    #[case::removing_workspace_does_not_count("app", "8-gone", None)]
    fn the_holder_is_the_workspace_claiming_the_item(
        #[case] repo: &str,
        #[case] branch: &str,
        #[case] want: Option<&str>,
    ) {
        let found = workspace_of(&state(), (repo, branch), 1_800_000_000_000, &id_of);

        assert_eq!(found.as_deref(), want);
    }

    #[rstest]
    #[case("git@github.com:o/r.git", Some("o/r"))]
    #[case("https://github.com/o/r", Some("o/r"))]
    #[case("https://github.com/o/r/", Some("o/r"))]
    #[case("ssh://git@github.com/o/r.git", Some("o/r"))]
    #[case("https://github.com/o/r/extra", None)]
    #[case("https://example.com/o/r", None)]
    fn the_slug_is_the_github_owner_and_repo(#[case] url: &str, #[case] want: Option<&str>) {
        assert_eq!(owner_repo(url).as_deref(), want);
    }
}
