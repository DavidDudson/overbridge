//! How far each workspace's work is from shipping, from the stage `obd` last recorded.
//!
//! Lower is closer. It only breaks ties: armada priority and ticket class are compared first.

use std::collections::BTreeMap;
use std::path::Path;

use serde_json::Value;

/// Work with no recorded stage.
pub const NOT_STARTED: u32 = 6;

/// The distance of a progress bar stage.
#[must_use]
pub fn of_stage(stage: &str) -> u32 {
    match stage {
        "merged" | "mergeable" | "sync-main" => 0,
        "ai-review" | "ai-fix" | "human-review" | "human-fix" => 1,
        "pr" | "ci" | "ci-fix" => 2,
        "check" | "check-fix" | "mob-review" | "review-fix" => 3,
        "implement" => 4,
        "plan" => 5,
        _ => NOT_STARTED,
    }
}

fn read_json(file: &Path) -> Option<Value> {
    serde_json::from_str(&std::fs::read_to_string(file).ok()?).ok()
}

/// From `<meta>/progress/<ws>.stage.json`.
#[must_use]
pub fn of_workspace(meta: &Path, ws: &str) -> u32 {
    read_json(&meta.join("progress").join(format!("{ws}.stage.json")))
        .and_then(|mark| mark.get("stage")?.as_str().map(of_stage))
        .unwrap_or(NOT_STARTED)
}

/// Whether `branch` names the work item `id`, as `12` or `ENG-12`.
fn names(branch: &str, id: &str) -> bool {
    if id.contains('-') {
        let (branch, id) = (branch.to_ascii_uppercase(), id.to_ascii_uppercase());

        return branch.match_indices(&id).any(|(at, _)| {
            let before = branch.get(..at).and_then(|head| head.chars().next_back());
            let after = branch.get(at..).and_then(|tail| tail.chars().nth(id.len()));

            !before.is_some_and(|last| last.is_ascii_alphanumeric())
                && !after.is_some_and(|next| next.is_ascii_digit())
        });
    }

    branch.split('/').any(|segment| {
        segment
            .trim_start_matches('#')
            .strip_prefix(id)
            .is_some_and(|rest| !rest.starts_with(|next: char| next.is_ascii_alphanumeric()))
    })
}

/// The claimed branches of each repo and the distance of each.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Items(BTreeMap<String, Vec<(String, u32)>>);

impl Items {
    #[must_use]
    pub fn of(&self, repo: &str, id: &str) -> u32 {
        self.0
            .get(repo)
            .into_iter()
            .flatten()
            .filter(|(branch, _)| names(branch, id))
            .map(|(_, behind)| *behind)
            .min()
            .unwrap_or(NOT_STARTED)
    }
}

/// From the claims in `<meta>/state.json`.
#[must_use]
pub fn items(meta: &Path) -> Items {
    let state = read_json(&meta.join("state.json")).unwrap_or_default();
    let claims = state
        .get("workspaces")
        .and_then(|all| all.as_object())
        .into_iter()
        .flatten()
        .flat_map(|(ws, found)| {
            let behind = of_workspace(meta, ws);
            found
                .get("repos")
                .and_then(|repos| repos.as_object())
                .into_iter()
                .flatten()
                .filter_map(move |(repo, claim)| {
                    Some((
                        repo.clone(),
                        (claim.get("branch")?.as_str()?.to_owned(), behind),
                    ))
                })
        });

    Items(claims.fold(BTreeMap::new(), |mut found, (repo, claim)| {
        found.entry(repo).or_insert_with(Vec::new).push(claim);
        found
    }))
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    #[rstest]
    #[case::in_review("human-review", 1)]
    #[case::in_ci("ci", 2)]
    #[case::implementing("implement", 4)]
    #[case::planning("plan", 5)]
    #[case::unknown("later", 6)]
    fn a_later_stage_is_closer(#[case] stage: &str, #[case] want: u32) {
        assert_eq!(of_stage(stage), want);
    }

    #[rstest]
    #[case::number("feat/7-x", "7", true)]
    #[case::hash("fix/#7", "7", true)]
    #[case::longer_number("feat/71-x", "7", false)]
    #[case::inside_a_word("v7-fix", "7", false)]
    #[case::key_with_underscore("x_eng-12_title", "ENG-12", true)]
    #[case::key_with_digit("ab2-3", "AB2-3", true)]
    #[case::longer_key_number("eng-123", "ENG-12", false)]
    fn a_branch_names_its_item(#[case] branch: &str, #[case] id: &str, #[case] want: bool) {
        assert_eq!(names(branch, id), want);
    }

    #[test]
    fn a_claimed_item_takes_its_workspaces_stage() {
        let meta = tempfile::tempdir().expect("dir");
        std::fs::create_dir_all(meta.path().join("progress")).expect("progress");
        std::fs::write(
            meta.path().join("progress/a.stage.json"),
            r#"{"stage":"ci"}"#,
        )
        .expect("mark");
        std::fs::write(
            meta.path().join("state.json"),
            r#"{"workspaces":{"a":{"repos":{"app":{"branch":"feat/7-x"},"web":{"branch":"eng-12-y"}}}}}"#,
        )
        .expect("state");

        let found = items(meta.path());

        assert_eq!(
            (
                found.of("app", "7"),
                found.of("web", "ENG-12"),
                found.of("app", "8")
            ),
            (2, 2, 6)
        );
    }
}
