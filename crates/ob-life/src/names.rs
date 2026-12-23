//! Workspace names are used once: one that any workspace holds or held, or that names a branch, goes to no new workspace.

use std::collections::BTreeSet;
use std::io::Write as _;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

use ob_git::bare_path;
use ob_spawn::capture;
use serde_json::{Map, Value};

use crate::Ctx;
use crate::add::read_repos;
use crate::failure::Failure;
use crate::order::is_removing;
use crate::state::read_state_value;

/// The file in the meta folder listing every name a workspace has had, one a line.
const LEDGER: &str = "ws-names";
const LIMIT: Duration = Duration::from_secs(60);

/// Add `name` to the ledger of used names.
pub(crate) fn remember(meta: &Path, name: &str) -> std::io::Result<()> {
    if used_before(meta, name) {
        return Ok(());
    }
    std::fs::create_dir_all(meta)?;
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(meta.join(LEDGER))?;

    writeln!(file, "{name}")
}

/// Whether a workspace had `name`: the ledger lists it, or it left a history file from before the ledger.
fn used_before(meta: &Path, name: &str) -> bool {
    std::fs::read_to_string(meta.join(LEDGER))
        .is_ok_and(|text| text.lines().any(|line| line == name))
        || meta.join("history").join(format!("{name}.jsonl")).exists()
}

/// The branch names a registered repo holds, locally or on origin.
fn branches(root: &Path) -> Result<BTreeSet<String>, Failure> {
    let mut found = BTreeSet::new();

    for spec in read_repos(root)? {
        let bare = bare_path(root, &spec.name);

        if !bare.exists() {
            continue;
        }
        let mut list = Command::new("git");

        list.arg("-C").arg(&bare).args([
            "for-each-ref",
            "--format=%(refname)",
            "refs/heads",
            "refs/remotes/origin",
        ]);
        let done = capture(&mut list, LIMIT)
            .ok()
            .filter(|done| done.success)
            .ok_or_else(|| Failure::say(format!("{}: cannot list its branches", spec.name)))?;

        found.extend(done.stdout.lines().filter_map(|line| {
            line.strip_prefix("refs/heads/")
                .or_else(|| line.strip_prefix("refs/remotes/origin/"))
                .map(str::to_owned)
        }));
    }

    Ok(found)
}

/// Whether `name` is spent: a workspace holds or held it, its folder is there, or a branch is named `name` or `task/name`.
pub(crate) fn is_taken(ctx: &Ctx<'_>, name: &str) -> Result<bool, Failure> {
    let listed = read_state_value(ctx)?.is_some_and(|state| {
        state
            .get("workspaces")
            .and_then(|all| all.get(name))
            .is_some()
    });

    if listed || ctx.env.root.join(name).exists() || used_before(&ctx.env.meta(), name) {
        return Ok(true);
    }
    let held = branches(&ctx.env.root)?;

    Ok(held.contains(name) || held.contains(&format!("task/{name}")))
}

/// `base`, then `base-2`, `base-3` and on.
pub(crate) fn candidates(base: &str) -> impl Iterator<Item = String> + '_ {
    std::iter::once(base.to_owned()).chain((2_u32..).map(move |count| format!("{base}-{count}")))
}

/// The first of [`candidates`] that is not taken.
pub(crate) fn free_name(ctx: &Ctx<'_>, base: &str) -> Result<String, Failure> {
    for name in candidates(base) {
        if !is_taken(ctx, &name)? {
            return Ok(name);
        }
    }

    Err(Failure::say(format!("no free name for '{base}'")))
}

/// Whether the live workspace `record` already has this claim: its claim on `repo` is `branch`, or it is still being built for `topic`.
pub(crate) fn holds_claim(
    record: &Map<String, Value>,
    (repo, branch): (&str, &str),
    topic: &str,
    now_ms: u64,
) -> bool {
    if is_removing(record, now_ms) {
        return false;
    }

    record
        .get("repos")
        .and_then(|repos| repos.get(repo))
        .and_then(|claim| claim.get("branch"))
        .and_then(Value::as_str)
        .map_or_else(
            || record.get("topic").and_then(Value::as_str) == Some(topic),
            |held| held == branch,
        )
}

#[cfg(test)]
mod tests {
    use rstest::rstest;
    use serde_json::json;

    use super::*;

    #[rstest]
    #[case::same_claim(json!({"repos": {"app": {"branch": "task/a"}}}), true)]
    #[case::other_claim(json!({"topic": "t", "repos": {"app": {"branch": "other"}}}), false)]
    #[case::being_built(json!({"topic": "t", "repos": {}}), true)]
    #[case::empty_workspace(json!({"repos": {}}), false)]
    #[case::removing(json!({"removing": {"since": "2100-01-01T00:00:00Z"}, "repos": {"app": {"branch": "task/a"}}}), false)]
    fn only_the_same_claim_is_reused(#[case] record: Value, #[case] want: bool) {
        let record = record.as_object().cloned().unwrap_or_default();

        assert_eq!(
            holds_claim(&record, ("app", "task/a"), "t", 1_800_000_000_000),
            want
        );
    }

    #[test]
    fn a_remembered_name_stays_used() {
        let meta = tempfile::tempdir().expect("temp dir");

        assert!(!used_before(meta.path(), "w1"));
        remember(meta.path(), "w1").expect("write");
        assert!(used_before(meta.path(), "w1"));
        assert!(!used_before(meta.path(), "w"));
    }
}
