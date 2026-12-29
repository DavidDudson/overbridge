//! The refusal of `gh issue` forms, and of single PR reads, that an overbridge command covers.

use ob_shellview::Invocation;

/// Whether `gh issue` is refused: it is from the next major release.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum GhIssue {
    #[default]
    Allowed,
    Refused,
}

impl From<bool> for GhIssue {
    fn from(next_major: bool) -> Self {
        if next_major {
            Self::Refused
        } else {
            Self::Allowed
        }
    }
}

/// The `--json` fields `overbridge gh issues` and `gh list` print.
const FIELDS: [&str; 9] = [
    "number",
    "title",
    "state",
    "url",
    "labels",
    "body",
    "comments",
    "assignees",
    "milestone",
];

/// A subcommand, the flags no overbridge command covers, and the command to use.
struct Form {
    subs: &'static [&'static str],
    uncovered: &'static [&'static str],
    instead: &'static str,
}

const FORMS: [Form; 8] = [
    Form {
        subs: &["view"],
        uncovered: &["--web", "-w", "--jq", "-q", "--template", "-t"],
        instead: "`overbridge gh issues <n>... [--body] [--comments]`",
    },
    Form {
        subs: &["list", "ls"],
        uncovered: &[
            "--web",
            "-w",
            "--author",
            "-A",
            "--mention",
            "--milestone",
            "-m",
            "--app",
            "--type",
            "--jq",
            "-q",
            "--template",
            "-t",
        ],
        instead: "`overbridge gh list [--state s] [--label l] [--assignee a]` (words to search for: `overbridge gh search --type issues <words>`)",
    },
    Form {
        subs: &["create", "new"],
        uncovered: &[
            "--web",
            "-w",
            "--milestone",
            "-m",
            "--project",
            "-p",
            "--template",
            "-T",
            "--recover",
            "--type",
            "--blocked-by",
            "--blocking",
            "--attach",
        ],
        instead: "`overbridge item create --title t --body-file -` (assign with `overbridge item edit <id> --add-assignee`)",
    },
    Form {
        subs: &["edit"],
        uncovered: &[
            "--milestone",
            "-m",
            "--remove-milestone",
            "--add-project",
            "--remove-project",
            "--type",
            "--remove-type",
            "--parent",
            "--remove-parent",
            "--add-sub-issue",
            "--remove-sub-issue",
            "--add-blocked-by",
            "--remove-blocked-by",
            "--add-blocking",
            "--remove-blocking",
            "--attach",
        ],
        instead: "`overbridge item edit <id> [--title t] [--body-file -] [--add-label l] [--add-assignee a]`",
    },
    Form {
        subs: &["comment"],
        uncovered: &[
            "--web",
            "-w",
            "--edit-last",
            "--delete-last",
            "--attach",
            "--editor",
            "-e",
        ],
        instead: "`overbridge item comment <id> --body-file -`",
    },
    Form {
        subs: &["close"],
        uncovered: &["--reason", "-r", "--duplicate-of"],
        instead: "`overbridge item close <id> --done` (comment first with `overbridge item comment`)",
    },
    Form {
        subs: &["reopen"],
        uncovered: &[],
        instead: "`overbridge item reopen <id>` (comment with `overbridge item comment`)",
    },
    Form {
        subs: &["status"],
        uncovered: &[],
        instead: "`overbridge gh list --assignee @me`",
    },
];

/// The subcommands that only read.
const READS: [&str; 5] = ["view", "diff", "list", "ls", "status"];

/// The `--json` fields of a PR that `overbridge gh issues` prints under gh's own name.
const PR_FIELDS: [&str; 11] = [
    "number",
    "title",
    "state",
    "url",
    "labels",
    "body",
    "comments",
    "isDraft",
    "mergeable",
    "mergeStateStatus",
    "reviewDecision",
];

const PR_FORMS: [Form; 2] = [
    Form {
        subs: &["view"],
        uncovered: &[
            "--web",
            "-w",
            "--jq",
            "-q",
            "--template",
            "-t",
            "--comments",
            "-c",
        ],
        instead: "`overbridge gh issues <n> [--body] [--comments]` (checks and threads: `overbridge gh pr-state <n>`)",
    },
    Form {
        subs: &["diff"],
        uncovered: &["--web", "-w", "--name-only", "--patch", "--exclude", "-e"],
        instead: "`overbridge gh diff <n>`",
    },
];

/// Whether `word` names one PR: a number or its URL. A branch, a variable or nothing does not.
fn names_a_pr(word: &str) -> bool {
    let number = word.strip_prefix('#').unwrap_or(word);

    (!number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit()))
        || word.contains("/pull/")
}

/// Why a `gh issue` or `gh pr` call is refused; a form overbridge cannot do passes.
pub(crate) fn refusal(calls: &[Invocation]) -> Option<String> {
    calls
        .iter()
        .filter(|call| call.program == "gh")
        .find_map(|call| refused(&call.args))
}

/// [`refusal`] of the reads alone, for a caller that may not write items at all.
pub(crate) fn read_refusal(calls: &[Invocation]) -> Option<String> {
    calls
        .iter()
        .filter(|call| {
            let sub = without_repo(&call.args).nth(1);
            sub.is_some_and(|sub| READS.contains(&sub))
        })
        .filter(|call| call.program == "gh")
        .find_map(|call| refused(&call.args))
}

/// Why `gh <args>` is refused.
pub(crate) fn refused(args: &[String]) -> Option<String> {
    let mut words = without_repo(args);
    let (noun, sub) = (words.next()?, words.next()?);
    let (forms, fields): (&[Form], &[&str]) = match noun {
        "issue" => (&FORMS, &FIELDS),
        "pr" => (&PR_FORMS, &PR_FIELDS),
        _ => return None,
    };
    let form = forms.iter().find(|form| form.subs.contains(&sub))?;
    let rest: Vec<&str> = words.collect();
    if noun == "pr" && !rest.iter().any(|word| names_a_pr(word)) {
        return None;
    }
    let passes = rest.iter().any(|word| {
        let flag = word.split_once('=').map_or(*word, |(flag, _)| flag);

        matches!(flag, "--help" | "-h") || form.uncovered.contains(&flag)
    }) || json_fields(&rest).any(|field| !fields.contains(&field));

    let elsewhere = if READS.contains(&sub) {
        "For another repository add `--repo <owner/name>`"
    } else {
        "It writes to the project this worktree configures (Jira when that is the tracker); for another repository run `overbridge request`"
    };

    (!passes).then(|| {
        format!(
            "`gh {noun} {sub}` is refused: use {}. It keeps the server's cached reads current. {elsewhere}",
            form.instead
        )
    })
}

/// The words of `args` without `-R <repo>`.
fn without_repo(args: &[String]) -> impl Iterator<Item = &str> {
    args.iter().enumerate().filter_map(|(at, word)| {
        let is_flag = matches!(word.as_str(), "-R" | "--repo") || word.starts_with("--repo=");
        let is_value = at
            .checked_sub(1)
            .and_then(|before| args.get(before))
            .is_some_and(|before| matches!(before.as_str(), "-R" | "--repo"));

        (!is_flag && !is_value).then_some(word.as_str())
    })
}

/// The fields `--json` asks for.
fn json_fields<'words>(words: &'words [&str]) -> impl Iterator<Item = &'words str> {
    words
        .iter()
        .enumerate()
        .filter_map(|(at, word)| match word.strip_prefix("--json") {
            Some("") => words.get(at.saturating_add(1)).copied(),
            Some(value) => value.strip_prefix('='),
            None => None,
        })
        .flat_map(|list| list.split(','))
}

#[cfg(test)]
mod tests {
    use ob_shellview::command_invocations;
    use rstest::rstest;

    use super::refusal;

    #[rstest]
    #[case::view("gh issue view 12", Some("overbridge gh issues"))]
    #[case::repo_first("gh -R o/r issue view 12", Some("overbridge gh issues"))]
    #[case::known_fields("gh issue view 12 --json title,comments", Some("overbridge gh issues"))]
    #[case::list("cd a && gh issue list --label bug", Some("overbridge gh list"))]
    #[case::create("gh issue create --title t --body b", Some("overbridge item create"))]
    #[case::edit("gh issue edit 3 --add-label x", Some("overbridge item edit"))]
    #[case::comment("gh issue comment 3 -b hi", Some("overbridge item comment"))]
    #[case::close("gh issue close 3", Some("overbridge item close"))]
    #[case::reopen("gh issue reopen 3", Some("overbridge item reopen"))]
    #[case::status("gh issue status", Some("--assignee @me"))]
    #[case::sub_issue_flag("gh issue edit 5 --add-sub-issue 7", None)]
    #[case::jq("gh issue view 5 --json title -q .title", None)]
    #[case::sub_issues("gh issue view 12 -R o/r --json subIssues", None)]
    #[case::not_planned("gh issue close 3 --reason 'not planned'", None)]
    #[case::web("gh issue view 12 --web", None)]
    #[case::help("gh issue create --help", None)]
    #[case::no_form("gh issue delete 3", None)]
    #[case::pr("gh pr view 3", Some("overbridge gh issues"))]
    #[case::pr_url(
        "gh pr view https://github.com/o/r/pull/3",
        Some("overbridge gh issues")
    )]
    #[case::pr_with_review_bodies("gh pr view 3 --comments", None)]
    #[case::pr_author("gh pr view 3 --json author", None)]
    #[case::pr_diff("gh -R o/r pr diff 3", Some("overbridge gh diff"))]
    #[case::pr_of_this_branch("gh pr view --json body", None)]
    #[case::pr_in_a_variable("gh pr view \"$pr\" --json body", None)]
    #[case::pr_uncovered_field("gh pr view 3 --json headRefName", None)]
    #[case::diff_names("gh pr diff 3 --name-only", None)]
    #[case::pr_write("gh pr merge 3", None)]
    #[case::quoted("echo 'gh issue view 3'", None)]
    fn names_the_overbridge_form(#[case] command: &str, #[case] named: Option<&str>) {
        let reason = refusal(&command_invocations(command));

        assert_eq!(reason.is_some(), named.is_some(), "{reason:?}");
        assert!(
            reason
                .unwrap_or_default()
                .contains(named.unwrap_or_default())
        );
    }
}
