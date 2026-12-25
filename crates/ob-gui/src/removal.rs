use ob_gui_views::{ActionCall, Fetch, kill_call, rm_backup_call, rm_call};
use ob_proto::gui::{LocalFile, LocalWork};

const SHA_LEN: usize = 7;
const NAMED: usize = 2;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Loss {
    pub(crate) count: usize,
    pub(crate) label: &'static str,
    pub(crate) detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Answer {
    pub(crate) label: &'static str,
    pub(crate) call: ActionCall,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Removal {
    pub(crate) title: String,
    pub(crate) message: String,
    pub(crate) losses: Vec<Loss>,
    pub(crate) blocked: Vec<String>,
    pub(crate) safe: Option<String>,
    pub(crate) confirm: Answer,
    pub(crate) destructive: bool,
    pub(crate) lose: Option<Answer>,
}

pub(crate) fn read(fetch: &dyn Fetch, ws: &str) -> Result<LocalWork, String> {
    if ws.contains('/') {
        return Err(format!("{ws} is not a workspace name"));
    }
    let body = fetch
        .get(&format!("/view/local/{ws}"))
        .map_err(|error| error.to_string())?;

    serde_json::from_str(&body).map_err(|error| format!("what {ws} holds is unreadable: {error}"))
}

fn clean(text: &str) -> String {
    text.chars().filter(|letter| !letter.is_control()).collect()
}

const fn plural<'a>(count: usize, one: &'a str, many: &'a str) -> &'a str {
    if count == 1 { one } else { many }
}

fn named(names: &[String]) -> String {
    let shown = names
        .iter()
        .take(NAMED)
        .cloned()
        .collect::<Vec<_>>()
        .join(", ");
    match names.len().saturating_sub(NAMED) {
        0 => shown,
        more => format!("{shown} +{more}"),
    }
}

fn losses(work: &LocalWork) -> Vec<Loss> {
    let commits: Vec<String> = work
        .repos
        .iter()
        .flat_map(|repo| &repo.commits)
        .map(|commit| commit.sha.chars().take(SHA_LEN).collect())
        .collect();
    let changed: Vec<&LocalFile> = work
        .repos
        .iter()
        .flat_map(|repo| &repo.uncommitted)
        .collect();
    let added: u64 = changed.iter().filter_map(|file| file.added).sum();
    let removed: u64 = changed.iter().filter_map(|file| file.removed).sum();
    let untracked: Vec<String> = work
        .repos
        .iter()
        .flat_map(|repo| &repo.untracked)
        .map(|file| clean(&file.path))
        .collect();

    [
        Loss {
            count: commits.len(),
            label: plural(commits.len(), "commit not pushed", "commits not pushed"),
            detail: named(&commits),
        },
        Loss {
            count: changed.len(),
            label: plural(
                changed.len(),
                "file with uncommitted changes",
                "files with uncommitted changes",
            ),
            detail: format!("+{added} −{removed}"),
        },
        Loss {
            count: untracked.len(),
            label: plural(untracked.len(), "untracked file", "untracked files"),
            detail: named(&untracked),
        },
    ]
    .into_iter()
    .filter(|loss| loss.count > 0)
    .collect()
}

fn safe(work: &LocalWork) -> Option<String> {
    let commits: u64 = work.repos.iter().filter_map(|repo| repo.safe.commits).sum();
    let pushed = (commits > 0).then(|| {
        let noun = if commits == 1 { "commit" } else { "commits" };
        format!("{commits} pushed {noun}")
    });
    let pulls = work.repos.iter().flat_map(|repo| {
        let pull = repo.safe.pr.map(|number| format!("pull request #{number}"));
        let comments = repo
            .safe
            .review_comments
            .filter(|count| *count > 0)
            .map(|count| {
                let noun = if count == 1 { "comment" } else { "comments" };
                format!("{count} review {noun}")
            });
        pull.into_iter().chain(comments)
    });
    let parts: Vec<String> = pushed.into_iter().chain(pulls).collect();

    (!parts.is_empty()).then(|| format!("Safe on GitHub: {}", parts.join(", ")))
}

pub(crate) fn removal(name: &str, title: Option<&str>, work: &LocalWork) -> Removal {
    let ws = work.ws.as_str();
    let losses = losses(work);
    let blocked: Vec<String> = work
        .repos
        .iter()
        .filter_map(|repo| {
            let why = repo.blocked.as_deref()?;
            Some(clean(&format!("{} cannot be backed up: {why}", repo.repo)))
        })
        .collect();
    let about = title.map(|title| format!("{}. ", clean(title).trim_end_matches('.')));
    let open = work.repos.iter().any(|repo| repo.safe.pr.is_some());
    let message = format!(
        "{}This deletes the worktree and stops its agent.{}",
        about.unwrap_or_default(),
        if open {
            " The pull request is left as it is."
        } else {
            ""
        },
    );
    let destructive = !blocked.is_empty() || losses.is_empty();
    let lose = Answer {
        label: "Remove and lose these",
        call: kill_call(ws),
    };
    let (confirm, lose) = if !blocked.is_empty() {
        (lose, None)
    } else if losses.is_empty() {
        let plain = Answer {
            label: "Remove",
            call: rm_call(ws),
        };
        (plain, None)
    } else {
        let backup = Answer {
            label: "Push to a backup branch, then remove",
            call: rm_backup_call(ws, &work.digest),
        };
        (backup, Some(lose))
    };

    Removal {
        title: format!("Remove {name}?"),
        message,
        losses,
        blocked,
        safe: safe(work),
        confirm,
        destructive,
        lose,
    }
}

#[cfg(test)]
mod tests {
    use ob_gui_views::{ActionCall, Fetch, FetchError, kill_call, rm_backup_call, rm_call};
    use ob_proto::gui::LocalWork;
    use pretty_assertions::assert_eq;

    use super::{Loss, read, removal};

    const FULL: &str = include_str!("../../../proto/fixtures/gui/gui-local.full.json");

    type Answered = (ActionCall, bool, Option<ActionCall>);

    struct Canned;

    impl Fetch for Canned {
        fn get(&self, _path: &str) -> Result<String, FetchError> {
            Ok(FULL.to_owned())
        }
    }

    fn full() -> LocalWork {
        read(&Canned, "w1").expect("the fixture reads")
    }

    fn backable() -> LocalWork {
        let mut work = full();
        work.repos.truncate(1);
        work
    }

    fn clean_tree() -> LocalWork {
        let mut work = backable();
        for repo in &mut work.repos {
            repo.commits.clear();
            repo.uncommitted.clear();
            repo.untracked.clear();
        }
        work
    }

    #[test]
    fn the_answers_follow_what_would_be_lost() {
        let digest = full().digest;
        let cases: [(LocalWork, Answered); 3] = [
            (
                backable(),
                (rm_backup_call("w1", &digest), false, Some(kill_call("w1"))),
            ),
            (clean_tree(), (rm_call("w1"), true, None)),
            (full(), (kill_call("w1"), true, None)),
        ];

        for (work, want) in cases {
            let got = removal("#7", None, &work);
            assert_eq!(
                (
                    got.confirm.call,
                    got.destructive,
                    got.lose.map(|lose| lose.call)
                ),
                want
            );
        }
    }

    #[test]
    fn it_lists_what_is_only_here_and_what_is_safe() {
        let got = removal("#7", Some("Store preferences."), &backable());
        let loss = |count, label, detail: &str| Loss {
            count,
            label,
            detail: detail.to_owned(),
        };

        assert_eq!(
            (
                got.title.as_str(),
                got.message.as_str(),
                got.safe.as_deref(),
                got.losses
            ),
            (
                "Remove #7?",
                "Store preferences. This deletes the worktree and stops its agent. The pull request is left as it is.",
                Some("Safe on GitHub: 4 pushed commits, pull request #214, 14 review comments"),
                vec![
                    loss(2, "commits not pushed", "3f9c1a7, b81d4e2"),
                    loss(2, "files with uncommitted changes", "+41 \u{2212}7"),
                    loss(1, "untracked file", "notes/rollout.md"),
                ]
            )
        );
    }

    #[test]
    fn the_safe_line_counts_review_comments() {
        let cases = [
            (None, "Safe on GitHub: 4 pushed commits, pull request #214"),
            (
                Some(0),
                "Safe on GitHub: 4 pushed commits, pull request #214",
            ),
            (
                Some(1),
                "Safe on GitHub: 4 pushed commits, pull request #214, 1 review comment",
            ),
        ];

        for (count, want) in cases {
            let mut work = backable();
            work.repos[0].safe.review_comments = count;

            assert_eq!(removal("#7", None, &work).safe.as_deref(), Some(want));
        }
    }

    #[test]
    fn a_workspace_name_with_a_slash_is_not_read() {
        assert_eq!(
            read(&Canned, "a/b"),
            Err("a/b is not a workspace name".to_owned())
        );
    }
}
