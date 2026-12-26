//! Which `gh` calls of a command write to GitHub: the hook drops its cache after one, the review guard refuses one.

use ob_shellview::js::{group, is_match, re};
use ob_shellview::{Invocation, command_invocations};
use regress::Regex;
use std::sync::LazyLock;

/// `#12` or `12`.
static NUMBER: LazyLock<Regex> = LazyLock::new(|| re(r"^#?(\d+)$", ""));
/// An item in a URL or a REST path.
static PATH_NUMBER: LazyLock<Regex> = LazyLock::new(|| re(r"(?:^|/)(?:issues|pulls?)/(\d+)", ""));
static MUTATION: LazyLock<Regex> = LazyLock::new(|| re(r"\bmutation\b", ""));

const ITEM_VERBS: [&str; 16] = [
    "close",
    "comment",
    "create",
    "delete",
    "develop",
    "edit",
    "lock",
    "merge",
    "pin",
    "ready",
    "reopen",
    "revert",
    "review",
    "transfer",
    "unlock",
    "update-branch",
];

/// The PR and issue numbers `command` writes to through `gh`: `Some(vec![])` for a write that names none, `None` for no write.
#[must_use]
pub fn gh_write(command: &str) -> Option<Vec<u64>> {
    if !command.contains("gh") {
        return None;
    }

    command_invocations(command)
        .iter()
        .filter_map(call_write)
        .fold(None, |all: Option<Vec<u64>>, numbers| {
            let mut all = all.unwrap_or_default();

            for number in numbers {
                if !all.contains(&number) {
                    all.push(number);
                }
            }

            Some(all)
        })
}

fn call_write(call: &Invocation) -> Option<Vec<u64>> {
    match call.program.as_str() {
        "gh" => gh_call(&call.args),
        "eval" => gh_write(&call.args.join(" ")),
        _ => None,
    }
}

/// `args` without `-R owner/repo`, which may sit before or after any subcommand.
fn without_repo(args: &[String]) -> impl Iterator<Item = &str> {
    args.iter()
        .scan(false, |value, word| {
            let skip = std::mem::replace(value, word == "-R" || word == "--repo");

            Some((!skip && !*value && !word.starts_with("--repo=")).then_some(word.as_str()))
        })
        .flatten()
}

fn gh_call(args: &[String]) -> Option<Vec<u64>> {
    let words: Vec<&str> = without_repo(args).collect();

    match words.as_slice() {
        ["api", rest @ ..] => api_write(rest),
        ["issue" | "pr", verb, rest @ ..] if ITEM_VERBS.contains(verb) => Some(
            item_number(rest)
                .filter(|_| *verb != "create")
                .into_iter()
                .collect(),
        ),
        ["run", "rerun" | "cancel" | "delete", ..] | ["workflow", "run", ..] => Some(Vec::new()),
        _ => None,
    }
}

fn captured(pattern: &Regex, word: &str) -> Option<u64> {
    pattern
        .find(word)
        .and_then(|found| group(&found, word, 1))
        .and_then(|number| number.parse().ok())
}

fn item_number(words: &[&str]) -> Option<u64> {
    words
        .iter()
        .find_map(|word| captured(&NUMBER, word))
        .or_else(|| words.iter().find_map(|word| captured(&PATH_NUMBER, word)))
}

/// The value of `-X` or `--method`, in any spelling.
fn method_of<'a>(words: &[&'a str]) -> Option<&'a str> {
    words.iter().enumerate().find_map(|(at, word)| match *word {
        "-X" | "--method" => words.get(at.saturating_add(1)).copied(),
        _ => word.strip_prefix("--method=").or_else(|| {
            word.strip_prefix("-X")
                .map(|rest| rest.trim_start_matches('='))
        }),
    })
}

fn sends_fields(word: &str) -> bool {
    word.starts_with("-f")
        || word.starts_with("-F")
        || ["--field", "--raw-field", "--input"]
            .iter()
            .any(|flag| word.split('=').next() == Some(*flag))
}

/// A GraphQL document read from a file or a variable cannot be seen, so it counts as a mutation.
fn unseen_query(word: &str) -> bool {
    word.starts_with("--input")
        || word
            .split_once("query=")
            .is_some_and(|(_, value)| value.starts_with(['@', '$']))
}

fn api_write(words: &[&str]) -> Option<Vec<u64>> {
    let graphql = words
        .iter()
        .any(|word| word.trim_start_matches('/') == "graphql");
    let writes = if graphql {
        words
            .iter()
            .any(|word| is_match(&MUTATION, word) || unseen_query(word))
    } else {
        method_of(words).map_or_else(
            || words.iter().any(|word| sends_fields(word)),
            |method| !method.eq_ignore_ascii_case("GET") && !method.eq_ignore_ascii_case("HEAD"),
        )
    };

    writes.then(|| {
        words
            .iter()
            .find_map(|word| captured(&PATH_NUMBER, word))
            .into_iter()
            .collect()
    })
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    #[rstest]
    #[case::merge("gh pr merge 12 --squash", Some(vec![12]))]
    #[case::repo_first("gh -R o/r pr merge 12", Some(vec![12]))]
    #[case::repo_between("gh pr --repo o/r merge 12", Some(vec![12]))]
    #[case::two("gh issue comment '#7' --body x && gh pr edit 8 --title y", Some(vec![7, 8]))]
    #[case::url("gh pr close https://github.com/o/r/pull/9", Some(vec![9]))]
    #[case::create("gh pr create --fill", Some(vec![]))]
    #[case::update_branch("gh pr update-branch 4", Some(vec![4]))]
    #[case::rerun("gh run rerun 99 --failed", Some(vec![]))]
    #[case::wrapped("bash -c 'gh pr ready 3'", Some(vec![3]))]
    #[case::eval("eval 'gh pr ready 3'", Some(vec![3]))]
    #[case::method("gh api -X POST repos/o/r/issues", Some(vec![]))]
    #[case::method_joined("gh api --method=patch repos/o/r/pulls/5", Some(vec![5]))]
    #[case::field("gh api repos/o/r/issues/6/comments -f body=hi", Some(vec![6]))]
    #[case::input("gh api repos/o/r/issues --input body.json", Some(vec![]))]
    #[case::mutation("gh api graphql -f query='\nmutation { x }'", Some(vec![]))]
    #[case::query_file("gh api graphql -F query=@q.graphql", Some(vec![]))]
    #[case::query("gh api graphql -f query='query { x }'", None)]
    #[case::get_with_fields("gh api -X GET repos/o/r/pulls -f state=open", None)]
    #[case::api_read("gh api repos/o/r/pulls/5", None)]
    #[case::view("gh pr view 12", None)]
    #[case::run_view("gh run view 9", None)]
    #[case::quoted("git commit -m 'gh pr merge 1'", None)]
    #[case::other("ls", None)]
    fn writes(#[case] command: &str, #[case] want: Option<Vec<u64>>) {
        assert_eq!(gh_write(command), want);
    }
}
