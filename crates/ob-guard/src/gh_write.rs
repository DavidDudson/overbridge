//! Which `gh` calls of a command write to GitHub: the hook drops its cache after one, the review guard refuses one.

use ob_shellview::Vocabulary;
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

/// What a command wrote through `gh`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Write {
    /// The PR and issue numbers it named.
    pub numbers: Vec<u64>,
    /// Some call named none, so anything in the repo may have changed.
    pub wide: bool,
}

impl Write {
    fn one(number: Option<u64>) -> Self {
        Self {
            numbers: number.into_iter().collect(),
            wide: number.is_none(),
        }
    }

    fn and(mut self, other: Self) -> Self {
        for number in other.numbers {
            if !self.numbers.contains(&number) {
                self.numbers.push(number);
            }
        }
        self.wide |= other.wide;
        self
    }
}

/// What `command` writes through `gh`, `None` for no write.
#[must_use]
pub fn gh_write(command: &str, vocabulary: Vocabulary) -> Option<Write> {
    gh_calls(command, vocabulary)
        .iter()
        .filter_map(|args| gh_call(args))
        .reduce(Write::and)
}

/// The arguments of each `gh` call `command` runs.
pub(crate) fn gh_calls(command: &str, vocabulary: Vocabulary) -> Vec<Vec<String>> {
    if !command.contains("gh") {
        return Vec::new();
    }

    command_invocations(command, vocabulary)
        .iter()
        .flat_map(|call| args_of(call, vocabulary))
        .collect()
}

fn args_of(call: &Invocation, vocabulary: Vocabulary) -> Vec<Vec<String>> {
    match call.program.as_str() {
        "gh" => vec![call.args.clone()],
        "overbridge" | "ws" | "ob" => own_gh(&call.args)
            .map(<[String]>::to_vec)
            .into_iter()
            .collect(),
        "eval" => gh_calls(&call.args.join(" "), vocabulary),
        // wrappers that run their words as a command: from a `gh` word on, or one quoted script
        "find" | "flock" | "watch" => call.args.iter().position(|word| word == "gh").map_or_else(
            || {
                call.args
                    .iter()
                    .flat_map(|word| gh_calls(word, vocabulary))
                    .collect()
            },
            |at| {
                vec![
                    call.args
                        .get(at.saturating_add(1)..)
                        .unwrap_or_default()
                        .to_vec(),
                ]
            },
        ),
        _ => Vec::new(),
    }
}

/// The `gh` words of an overbridge command that runs the real `gh`: `gh api` and the PR writes.
pub(crate) fn own_gh(args: &[String]) -> Option<&[String]> {
    match args {
        [gh, rest @ ..] if gh == "gh" => match rest {
            [api, ..] if api == "api" => Some(rest),
            [pr, verb, ..]
                if pr == "pr" && matches!(verb.as_str(), "create" | "edit" | "ready" | "merge") =>
            {
                Some(rest)
            }
            [stack, verb, ..] if stack == "stack" && verb == "submit" => Some(rest),
            _ => None,
        },
        _ => None,
    }
}

/// Flags of the `gh pr` write verbs whose next word is a value.
const VALUE_FLAGS: &[&str] = &[
    "-t",
    "--title",
    "-b",
    "--body",
    "-F",
    "--body-file",
    "-B",
    "--base",
    "-H",
    "--head",
    "-a",
    "--assignee",
    "-l",
    "--label",
    "-m",
    "--milestone",
    "-p",
    "--project",
    "-r",
    "--reviewer",
    "-R",
    "--repo",
    "-T",
    "--template",
    "--recover",
    "--in",
    "--subject",
    "--author-email",
    "--match-head-commit",
    "--add-assignee",
    "--add-label",
    "--add-project",
    "--add-reviewer",
    "--remove-assignee",
    "--remove-label",
    "--remove-project",
    "--remove-reviewer",
];

/// Whether `word` after `gh pr <verb>` takes the next word as its value.
#[must_use]
pub fn takes_value(verb: &str, word: &str) -> bool {
    // `-m` is --merge and `-r` --rebase there, not --milestone and --reviewer
    VALUE_FLAGS.contains(&word) && !(verb == "merge" && matches!(word, "-m" | "-r"))
}

/// The words that are neither a flag's value.
fn positionals<'word>(verb: &str, words: &[&'word str]) -> Vec<&'word str> {
    words
        .iter()
        .scan(false, |value, &word| {
            let is_value = std::mem::replace(value, false);
            *value = !is_value && takes_value(verb, word);

            Some((!is_value && !word.starts_with('-')).then_some(word))
        })
        .flatten()
        .collect()
}

/// What the words of one `gh pr` call write.
#[must_use]
pub fn pr_write(args: &[String]) -> Option<Write> {
    gh_call(args)
}

/// `args` without `-R owner/repo` in any spelling, which may sit before or after any subcommand.
pub(crate) fn without_repo(args: &[String]) -> impl Iterator<Item = &str> {
    args.iter()
        .scan(false, |value, word| {
            let skip = std::mem::replace(value, word == "-R" || word == "--repo");

            let attached = word.starts_with("-R") || word.starts_with("--repo=");

            Some((!skip && !*value && !attached).then_some(word.as_str()))
        })
        .flatten()
}

pub(crate) fn gh_call(args: &[String]) -> Option<Write> {
    let words: Vec<&str> = without_repo(args).collect();

    match words.as_slice() {
        ["api", rest @ ..] => api_write(rest),
        [
            "pr",
            verb @ ("create" | "edit" | "ready" | "merge"),
            rest @ ..,
        ] => Some(Write::one(
            item_number(&positionals(verb, rest)).filter(|_| *verb != "create"),
        )),
        ["issue" | "pr", verb, rest @ ..] if ITEM_VERBS.contains(verb) => {
            Some(Write::one(item_number(rest).filter(|_| *verb != "create")))
        }
        ["run", "rerun" | "cancel" | "delete", ..] | ["workflow", "run", ..] => {
            Some(Write::one(None))
        }
        _ => None,
    }
}

/// Whether `command` posts comment text to GitHub or Jira, for `comments.mode`.
#[must_use]
pub fn posts_comment(command: &str, vocabulary: Vocabulary) -> bool {
    gh_calls(command, vocabulary)
        .iter()
        .any(|args| gh_comments(args))
        || command.contains("jira")
            && command_invocations(command, vocabulary)
                .iter()
                .any(|call| call.program == "jira" && jira_comments(&call.args))
}

fn jira_comments(args: &[String]) -> bool {
    match args {
        [issue, comment, ..] if issue == "issue" && comment == "comment" => true,
        [issue, verb, rest @ ..] if issue == "issue" && verb == "move" => rest
            .iter()
            .any(|word| word.split('=').next() == Some("--comment")),
        _ => false,
    }
}

/// The `owner/name` of every repo `command` names outright: its own setting counts, not only the
/// workspace's.
pub(crate) fn named_repos(command: &str, vocabulary: Vocabulary) -> Vec<String> {
    let from_env: Vec<String> = command_invocations(command, vocabulary)
        .iter()
        .flat_map(|call| &call.env)
        .filter_map(|var| var.strip_prefix("GH_REPO="))
        .filter_map(slug)
        .collect();

    gh_calls(command, vocabulary)
        .iter()
        .flat_map(|args| {
            let flagged = args.windows(2).filter_map(|pair| match pair {
                [flag, value] if flag == "-R" || flag == "--repo" => Some(value.as_str()),
                _ => None,
            });
            let attached = args.iter().filter_map(|word| {
                word.strip_prefix("--repo=")
                    .or_else(|| word.strip_prefix("-R"))
                    .or_else(|| word.strip_prefix("https://github.com/"))
                    .or_else(|| api_path(word).strip_prefix("repos/"))
            });

            flagged.chain(attached).filter_map(slug)
        })
        .chain(from_env)
        .collect()
}

/// `owner/name` out of `[host/]owner/name[/...]`.
fn slug(value: &str) -> Option<String> {
    let value = value.strip_prefix("github.com/").unwrap_or(value);
    let mut parts = value.split('/');
    let (owner, name) = (parts.next()?, parts.next()?);

    (!owner.is_empty() && !name.is_empty()).then(|| format!("{owner}/{name}"))
}

fn api_path(word: &str) -> &str {
    word.strip_prefix("https://api.github.com")
        .unwrap_or(word)
        .trim_start_matches('/')
}

/// Whether `flag` passes a comment to a close or reopen, `-c` also inside a cluster such as `-dc`.
fn comment_flag(flag: &str) -> bool {
    flag.split('=').next() == Some("--comment")
        || flag
            .strip_prefix('-')
            .is_some_and(|short| !short.starts_with('-') && short.contains('c'))
}

fn gh_comments(args: &[String]) -> bool {
    let words: Vec<&str> = without_repo(args).collect();

    match words.as_slice() {
        ["issue" | "pr", "comment", ..] | ["pr", "review", ..] => true,
        ["issue" | "pr", "close" | "reopen", rest @ ..] => {
            rest.iter().any(|word| comment_flag(word))
        }
        ["api", rest @ ..] => api_write(rest).is_some() && api_comments(rest),
        _ => false,
    }
}

/// A mutation the guard cannot see may be a comment.
fn api_comments(words: &[&str]) -> bool {
    const PATHS: [&str; 3] = ["/comments", "/reviews", "/replies"];
    const MUTATIONS: [&str; 3] = ["Comment", "PullRequestReview", "ThreadReply"];

    let graphql = words
        .iter()
        .any(|word| word.trim_start_matches('/') == "graphql");

    words.iter().any(|word| {
        if graphql {
            unseen_query(word) || MUTATIONS.iter().any(|name| word.contains(name))
        } else {
            api_path(word).starts_with("repos/") && PATHS.iter().any(|path| word.contains(path))
        }
    })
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
pub(crate) fn method_of<'a>(words: &[&'a str]) -> Option<&'a str> {
    words.iter().enumerate().find_map(|(at, word)| match *word {
        "-X" | "--method" => words.get(at.saturating_add(1)).copied(),
        _ => word.strip_prefix("--method=").or_else(|| {
            word.strip_prefix("-X")
                .map(|rest| rest.trim_start_matches('='))
        }),
    })
}

pub(crate) fn sends_fields(word: &str) -> bool {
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

fn api_write(words: &[&str]) -> Option<Write> {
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

    // only the endpoint names the item: a field value may quote another one's URL
    writes.then(|| {
        Write::one(
            words
                .iter()
                .find(|word| word.trim_start_matches('/').starts_with("repos/"))
                .and_then(|word| captured(&PATH_NUMBER, word)),
        )
    })
}

#[cfg(test)]
mod tests {
    const WORDS: Vocabulary = ob_provider_all::PROVIDERS.vocabulary();

    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    #[rstest]
    #[case::issue("gh issue comment 7 --body x", true)]
    #[case::pr("gh -R o/r pr comment 7 -b x", true)]
    #[case::review("gh pr review 7 --approve", true)]
    #[case::close_with_text("gh issue close 7 --comment done", true)]
    #[case::short_flag("gh pr close 7 -c done", true)]
    #[case::close_alone("gh pr close 7", false)]
    #[case::create("gh pr create --fill", false)]
    #[case::rest_comment("gh api repos/o/r/issues/6/comments -f body=hi", true)]
    #[case::through_overbridge("overbridge gh api -X POST repos/o/r/pulls/4/reviews", true)]
    #[case::rest_read("gh api repos/o/r/issues/6/comments", false)]
    #[case::rest_other("gh api -X POST repos/o/r/issues", false)]
    #[case::mutation(
        "gh api graphql -f query='mutation { addComment(input: {}) { id } }'",
        true
    )]
    #[case::unseen("gh api graphql -F query=@q.graphql", true)]
    #[case::resolve(
        "gh api graphql -f query='mutation { resolveReviewThread(input: {}) { id } }'",
        false
    )]
    #[case::jira("jira issue comment add ENG-1 hi", true)]
    #[case::jira_view("jira issue view ENG-1 --comments 5", false)]
    #[case::jira_move("jira issue move ENG-1 Done --comment shipped", true)]
    #[case::jira_move_alone("jira issue move ENG-1 Done", false)]
    #[case::short_cluster("gh pr close 7 -dc done", true)]
    #[case::full_url(
        "gh api https://api.github.com/repos/o/r/issues/6/comments -f body=hi",
        true
    )]
    #[case::quoted("git commit -m 'gh pr comment 1'", false)]
    fn a_comment_is_told_apart(#[case] command: &str, #[case] want: bool) {
        assert_eq!(posts_comment(command, WORDS), want);
    }

    #[rstest]
    #[case::merge("gh pr merge 12 --squash", Some((vec![12], false)))]
    #[case::repo_first("gh -R o/r pr merge 12", Some((vec![12], false)))]
    #[case::repo_between("gh pr --repo o/r merge 12", Some((vec![12], false)))]
    #[case::two("gh issue comment '#7' --body x && gh pr edit 8 --title y", Some((vec![7, 8], false)))]
    #[case::url("gh pr close https://github.com/o/r/pull/9", Some((vec![9], false)))]
    #[case::create("gh pr create --fill", Some((vec![], true)))]
    #[case::update_branch("gh pr update-branch 4", Some((vec![4], false)))]
    #[case::rerun("gh run rerun 99 --failed", Some((vec![], true)))]
    #[case::wrapped("bash -c 'gh pr ready 3'", Some((vec![3], false)))]
    #[case::eval("eval 'gh pr ready 3'", Some((vec![3], false)))]
    #[case::method("gh api -X POST repos/o/r/issues", Some((vec![], true)))]
    #[case::method_joined("gh api --method=patch repos/o/r/pulls/5", Some((vec![5], false)))]
    #[case::field("gh api repos/o/r/issues/6/comments -f body=hi", Some((vec![6], false)))]
    #[case::input("gh api repos/o/r/issues --input body.json", Some((vec![], true)))]
    #[case::mutation("gh api graphql -f query='\nmutation { x }'", Some((vec![], true)))]
    #[case::query_file("gh api graphql -F query=@q.graphql", Some((vec![], true)))]
    #[case::query("gh api graphql -f query='query { x }'", None)]
    #[case::get_with_fields("gh api -X GET repos/o/r/pulls -f state=open", None)]
    #[case::api_read("gh api repos/o/r/pulls/5", None)]
    #[case::view("gh pr view 12", None)]
    #[case::run_view("gh run view 9", None)]
    #[case::quoted("git commit -m 'gh pr merge 1'", None)]
    #[case::repo_attached("gh -Ro/r pr merge 12", Some((vec![12], false)))]
    #[case::flock("flock /tmp/l gh pr merge 12", Some((vec![12], false)))]
    #[case::watch("watch -n5 'gh run rerun 9'", Some((vec![], true)))]
    #[case::find("find . -exec gh pr ready 3 ;", Some((vec![3], false)))]
    #[case::item_and_wide("gh run rerun 9 && gh pr comment 5 -b x", Some((vec![5], true)))]
    #[case::url_in_field("gh api -f body=https://github.com/o/r/pull/9 repos/o/r/issues/6", Some((vec![6], false)))]
    #[case::through_overbridge("overbridge gh api -X POST repos/o/r/issues/4/comments", Some((vec![4], false)))]
    #[case::read_through_overbridge("overbridge gh api repos/o/r/pulls/5", None)]
    #[case::repo_name_is_a_number("overbridge gh pr ready --in 123 12", Some((vec![12], false)))]
    #[case::merge_through_overbridge("overbridge gh pr merge 12 --in app", Some((vec![12], false)))]
    #[case::create_through_overbridge("overbridge gh pr create --in app --fill", Some((vec![], true)))]
    #[case::other("ls", None)]
    fn writes(#[case] command: &str, #[case] want: Option<(Vec<u64>, bool)>) {
        let want = want.map(|(numbers, wide)| Write { numbers, wide });

        assert_eq!(gh_write(command, WORDS), want);
    }
}
