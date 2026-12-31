//! Whether a finished workspace can be started again, and on which branches. The window shows the refusal and
//! `overbridge restart` rechecks it, so both read it here.

use std::path::{Path, PathBuf};

use ob_fs::outcome::{EndClaim, Outcome};

pub const NOT_RECORDED: &str = "removed before overbridge recorded what it needs to start again";
pub const NO_CONVERSATION: &str = "its conversation is gone";
pub const NEVER: &str = "a review, admin or orchestration workspace is not started again";

/// Whether Claude Code still holds a conversation had in workspace `ws`: in its first repo's worktree, or in its
/// own folder. `projects` is Claude Code's `projects` folder.
#[must_use]
pub fn has_conversation(projects: &Path, root: &Path, ws: &str, claims: &[EndClaim]) -> bool {
    let home = root.join(ws);
    let first = claims.first().map(|claim| home.join(&claim.repo));

    first.into_iter().chain([home]).any(|dir| {
        let folder = projects.join(ob_fs::claude_project_folder(&dir.to_string_lossy()));

        std::fs::read_dir(folder).is_ok_and(|entries| {
            entries
                .filter_map(Result::ok)
                .any(|entry| entry.path().extension().is_some_and(|kind| kind == "jsonl"))
        })
    })
}

/// Claude Code's `projects` folder, from the environment.
#[must_use]
pub fn projects_dir(var: &dyn Fn(&str) -> Option<String>) -> Option<PathBuf> {
    var("CLAUDE_CONFIG_DIR")
        .filter(|configured| !configured.is_empty())
        .map(PathBuf::from)
        .or_else(|| var("HOME").map(|home| Path::new(&home).join(".claude")))
        .map(|base| base.join("projects"))
}

/// Whether the branch of `claim` had its PR merged, so work goes on from a new one.
#[must_use]
pub fn merged(record: &Outcome, claim: &EndClaim) -> bool {
    claim.branch.as_ref().is_some_and(|branch| {
        record
            .layers
            .get(&format!("{}@{branch}", claim.repo))
            .and_then(|layer| layer.pr.as_ref())
            .is_some_and(|pr| pr.state.as_deref() == Some("merged"))
    })
}

/// `record` with the pull request of `branch` marked merged.
#[must_use]
pub fn with_merged(mut record: Outcome, repo: &str, branch: &str) -> Outcome {
    let layer = record.layers.entry(format!("{repo}@{branch}")).or_default();
    repo.clone_into(&mut layer.repo);
    branch.clone_into(&mut layer.branch);
    layer.pr.get_or_insert_default().state = Some("merged".to_owned());

    record
}

/// Why the workspace of `record` cannot be started again, apart from claims. `conversation` is `None` when it
/// could not be looked for.
#[must_use]
pub fn refusal(record: &Outcome, conversation: Option<bool>) -> Option<&'static str> {
    match record.end.as_ref().and_then(|end| end.restart.as_ref()) {
        None => Some(NOT_RECORDED),
        Some(held) if held.never => Some(NEVER),
        Some(_) => (conversation == Some(false)).then_some(NO_CONVERSATION),
    }
}

/// What a claim refusal says, as `checkout` words it.
#[must_use]
pub fn claimed(repo: &str, branch: &str, owner: &str) -> String {
    format!("{repo} {branch} (or its stack or issue) is claimed by workspace {owner}")
}

#[cfg(test)]
mod tests {
    use ob_fs::outcome::{End, Layer, PullRequest, Restart};
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    fn ended(restart: Option<Restart>) -> Outcome {
        Outcome {
            end: Some(End {
                restart,
                ..End::default()
            }),
            ..Outcome::default()
        }
    }

    #[rstest]
    #[case::not_recorded(None, Some(true), Some(NOT_RECORDED))]
    #[case::conversation_gone(Some(Restart::default()), Some(false), Some(NO_CONVERSATION))]
    #[case::conversation_kept(Some(Restart::default()), Some(true), None)]
    #[case::not_looked_for(Some(Restart::default()), None, None)]
    #[case::never(Some(Restart { never: true, ..Restart::default() }), Some(true), Some(NEVER))]
    fn says_why_it_cannot_start_again(
        #[case] restart: Option<Restart>,
        #[case] conversation: Option<bool>,
        #[case] expected: Option<&str>,
    ) {
        assert_eq!(refusal(&ended(restart), conversation), expected);
    }

    #[rstest]
    #[case::merged(Some("merged"), true)]
    #[case::closed(Some("closed"), false)]
    #[case::unknown(None, false)]
    fn only_a_merged_pr_leaves_its_branch(#[case] state: Option<&str>, #[case] expected: bool) {
        let mut record = ended(None);
        record.layers.insert(
            "app@12-x".to_owned(),
            Layer {
                pr: Some(PullRequest {
                    number: 4,
                    state: state.map(str::to_owned),
                    ..PullRequest::default()
                }),
                ..Layer::default()
            },
        );
        let claim = EndClaim {
            repo: "app".to_owned(),
            branch: Some("12-x".to_owned()),
            ..EndClaim::default()
        };

        assert_eq!(merged(&record, &claim), expected);
    }

    #[rstest]
    #[case::in_the_first_repo("ws/app")]
    #[case::in_the_workspace_folder("ws")]
    fn finds_a_conversation_wherever_the_agent_ran(#[case] ran_in: &str) {
        let held = tempfile::tempdir().expect("a folder");
        let (projects, root) = (held.path().join("projects"), held.path().join("root"));
        let claims = [EndClaim {
            repo: "app".to_owned(),
            ..EndClaim::default()
        }];
        assert_eq!(has_conversation(&projects, &root, "ws", &claims), false);

        let dir = root.join(ran_in);
        let folder = projects.join(ob_fs::claude_project_folder(&dir.to_string_lossy()));
        std::fs::create_dir_all(&folder).expect("the folder");
        std::fs::write(folder.join("a.jsonl"), "{}").expect("a transcript");

        assert_eq!(has_conversation(&projects, &root, "ws", &claims), true);
    }
}
