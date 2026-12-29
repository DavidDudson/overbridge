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

/// The work item a branch names, as `12` or `ENG-12`: the first path segment that starts with one.
fn item_of(branch: &str) -> Option<String> {
    branch.split('/').find_map(|segment| {
        let mut parts = segment.split('-');
        let first = parts.next()?.trim_start_matches('#');
        let number =
            |word: &str| !word.is_empty() && word.bytes().all(|byte| byte.is_ascii_digit());

        if number(first) {
            return Some(first.to_owned());
        }
        let second = parts.next()?;
        (first.bytes().all(|byte| byte.is_ascii_alphabetic()) && number(second))
            .then(|| format!("{}-{second}", first.to_ascii_uppercase()))
    })
}

/// The distance of each item a workspace claims a branch of.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Items(BTreeMap<(String, String), u32>);

impl Items {
    #[must_use]
    pub fn of(&self, repo: &str, id: &str) -> u32 {
        self.0
            .get(&(repo.to_owned(), id.to_owned()))
            .copied()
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
        .flatten();

    Items(
        claims
            .flat_map(|(ws, found)| {
                let behind = of_workspace(meta, ws);
                found
                    .get("repos")
                    .and_then(|repos| repos.as_object())
                    .into_iter()
                    .flatten()
                    .filter_map(move |(repo, claim)| {
                        let id = item_of(claim.get("branch")?.as_str()?)?;

                        Some(((repo.clone(), id), behind))
                    })
            })
            .collect(),
    )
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
