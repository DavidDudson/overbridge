//! The refusal of direct GitHub access: `gh` calls of the nouns below and requests to api.github.com.

use crate::gh_write::without_repo;
use ob_shellview::{Invocation, command_invocations};

/// Whether direct GitHub access is refused: it is from the next major release.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum GhDirect {
    #[default]
    Allowed,
    Refused,
}

impl From<bool> for GhDirect {
    fn from(next_major: bool) -> Self {
        if next_major {
            Self::Refused
        } else {
            Self::Allowed
        }
    }
}

/// The `gh` nouns that are refused; the rest (`stack`, `release`, `repo`, `workflow`, `auth`) pass.
const NOUNS: [&str; 5] = ["api", "issue", "pr", "run", "search"];

/// What to use when no narrower command covers a call.
const API: &str =
    "`overbridge gh api <endpoint> [gh api flags]` (REST or GraphQL, reads and writes)";

const REPO: &str = " For another repository add `--repo <owner/name>`";
const TRACKER: &str = " It writes to the project this worktree configures (Jira when that is the tracker); for another repository run `overbridge request`";

/// The `--json` fields `overbridge gh issues` and `gh list` print.
const ISSUE_FIELDS: [&str; 9] = [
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

/// Flags that change what `gh` prints or opens, which no overbridge command takes.
const OUTPUT: [&str; 7] = ["--web", "-w", "--jq", "-q", "--template", "-t", "--json"];

/// Subcommands of one noun, the flags its command lacks, the `--json` fields it prints, and that command.
struct Form {
    noun: &'static str,
    subs: &'static [&'static str],
    uncovered: &'static [&'static str],
    fields: &'static [&'static str],
    instead: &'static str,
    note: &'static str,
}

impl Form {
    fn covers(&self, words: &[&str]) -> bool {
        !words.iter().any(|word| {
            let flag = word.split_once('=').map_or(*word, |(flag, _)| flag);

            self.uncovered.contains(&flag)
        }) && json_fields(words).all(|field| self.fields.contains(&field))
    }
}

const FORMS: [Form; 22] = [
    Form {
        noun: "issue",
        subs: &["view"],
        uncovered: &["--web", "-w", "--jq", "-q", "--template", "-t"],
        instead: "`overbridge gh issues <n>... [--body] [--comments]`",
        fields: &ISSUE_FIELDS,
        note: REPO,
    },
    Form {
        noun: "issue",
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
        fields: &ISSUE_FIELDS,
        note: REPO,
    },
    Form {
        noun: "issue",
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
        fields: &ISSUE_FIELDS,
        note: TRACKER,
    },
    Form {
        noun: "issue",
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
        fields: &ISSUE_FIELDS,
        note: TRACKER,
    },
    Form {
        noun: "issue",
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
        fields: &ISSUE_FIELDS,
        note: TRACKER,
    },
    Form {
        noun: "issue",
        subs: &["close"],
        uncovered: &["--reason", "-r", "--duplicate-of"],
        instead: "`overbridge item close <id> --done` (comment first with `overbridge item comment`)",
        fields: &ISSUE_FIELDS,
        note: TRACKER,
    },
    Form {
        noun: "issue",
        subs: &["reopen"],
        uncovered: &[],
        instead: "`overbridge item reopen <id>` (comment with `overbridge item comment`)",
        fields: &ISSUE_FIELDS,
        note: TRACKER,
    },
    Form {
        noun: "issue",
        subs: &["status"],
        uncovered: &[],
        instead: "`overbridge gh list --assignee @me`",
        fields: &ISSUE_FIELDS,
        note: REPO,
    },
    Form {
        noun: "pr",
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
        instead: "`overbridge gh issues <n> [--body] [--comments]` (find `<n>`, checks and threads with `overbridge gh pr-state`)",
        fields: &PR_FIELDS,
        note: REPO,
    },
    Form {
        noun: "pr",
        subs: &["diff"],
        uncovered: &["--web", "-w", "--name-only", "--patch", "--exclude", "-e"],
        instead: "`overbridge gh diff <n>` (find `<n>` with `overbridge gh pr-state`)",
        fields: &[],
        note: REPO,
    },
    Form {
        noun: "pr",
        subs: &["list", "ls"],
        uncovered: &[
            "--web",
            "-w",
            "--jq",
            "-q",
            "--template",
            "-t",
            "--author",
            "-A",
            "--label",
            "-l",
            "--assignee",
            "-a",
            "--app",
            "--draft",
            "-d",
        ],
        instead: "`overbridge gh prs (--head <branch> | --search <text>) [--state s]`",
        fields: &PR_FIELDS,
        note: REPO,
    },
    Form {
        noun: "pr",
        subs: &["checks", "status"],
        uncovered: &OUTPUT,
        instead: "`overbridge gh pr-state [<n>]`",
        fields: &[],
        note: REPO,
    },
    Form {
        noun: "pr",
        subs: &["create", "new"],
        uncovered: &[],
        instead: "`overbridge gh pr create [--in <repo>] [gh flags]`",
        fields: &[],
        note: "",
    },
    Form {
        noun: "pr",
        subs: &["edit"],
        uncovered: &[],
        instead: "`overbridge gh pr edit [<n>] [--in <repo>] [gh flags]`",
        fields: &[],
        note: "",
    },
    Form {
        noun: "pr",
        subs: &["ready"],
        uncovered: &[],
        instead: "`overbridge gh pr ready [<n>] [--in <repo>]`",
        fields: &[],
        note: "",
    },
    Form {
        noun: "pr",
        subs: &["merge"],
        uncovered: &[],
        instead: "`overbridge gh pr merge [<n>] [--in <repo>] [gh flags]`",
        fields: &[],
        note: "",
    },
    Form {
        noun: "pr",
        subs: &["checkout", "co"],
        uncovered: &[],
        instead: "`overbridge checkout <repo> '#<pr>'`",
        fields: &[],
        note: "",
    },
    Form {
        noun: "run",
        subs: &["view"],
        uncovered: &OUTPUT,
        instead: "`overbridge ci logs [repo] [--run <id>] [--job <id>]`",
        fields: &[],
        note: "",
    },
    Form {
        noun: "run",
        subs: &["list", "ls"],
        uncovered: &OUTPUT,
        instead: "`overbridge pr checks` for a PR, or `overbridge ci main [repo] --logs` for the default branch",
        fields: &[],
        note: "",
    },
    Form {
        noun: "run",
        subs: &["rerun"],
        uncovered: &[],
        instead: "`overbridge ci rerun [repo] [--pr <n>] --check <name>` (by run id: `overbridge gh api -X POST repos/<owner>/<repo>/actions/runs/<id>/rerun-failed-jobs`)",
        fields: &[],
        note: "",
    },
    Form {
        noun: "search",
        subs: &["issues"],
        uncovered: &OUTPUT,
        instead: "`overbridge gh search <query> --type issues` (filters go in the query, such as `author:x`)",
        fields: &[],
        note: REPO,
    },
    Form {
        noun: "search",
        subs: &["prs"],
        uncovered: &OUTPUT,
        instead: "`overbridge gh search <query> --type prs` (filters go in the query, such as `author:x`)",
        fields: &[],
        note: REPO,
    },
];

/// Why a `gh` call or a request to api.github.com is refused.
pub(crate) fn refusal(calls: &[Invocation]) -> Option<String> {
    calls.iter().find_map(|call| match call.program.as_str() {
        "gh" => refused(&call.args),
        program if HTTP_CLIENTS.contains(&program) => {
            refused_request(&targets(program, &call.args))
        }
        "eval" => refusal(&command_invocations(&call.args.join(" "))),
        "find" | "flock" | "watch" => wrapped_refusal(&call.args),
        _ => None,
    })
}

/// A wrapper runs its words as a command: from a `gh` or HTTP client word on, or one quoted script.
fn wrapped_refusal(args: &[String]) -> Option<String> {
    let runs = args.iter().position(|word| {
        matches!(word.as_str(), "gh" | "overbridge" | "ws" | "ob")
            || HTTP_CLIENTS.contains(&word.as_str())
    });

    match runs.and_then(|at| args.get(at..)) {
        Some([program, ..]) if matches!(program.as_str(), "overbridge" | "ws" | "ob") => None,
        Some([program, rest @ ..]) if program == "gh" => refused(rest),
        Some([program, rest @ ..]) => refused_request(&targets(program, rest)),
        _ => args
            .iter()
            .find_map(|word| refusal(&command_invocations(word))),
    }
}

/// The words of a client call that may name its destination: a curl or wget data value is not one.
fn targets(program: &str, args: &[String]) -> Vec<String> {
    let data_flags: &[&str] = match program {
        "curl" | "curlie" => &CURL_DATA,
        "wget" => &WGET_DATA,
        _ => &[],
    };

    args.iter()
        .enumerate()
        .filter(|(at, _)| {
            at.checked_sub(1)
                .and_then(|before| args.get(before))
                .is_none_or(|before| !data_flags.contains(&before.as_str()))
        })
        .map(|(_, word)| word.clone())
        .collect()
}

/// [`refusal`] without the `gh` writes, for a caller that may not write at all.
pub(crate) fn read_refusal(calls: &[Invocation]) -> Option<String> {
    let reads: Vec<Invocation> = calls
        .iter()
        .filter(|call| call.program != "gh" || crate::gh_write::gh_call(&call.args).is_none())
        .cloned()
        .collect();

    refusal(&reads)
}

/// Why `gh <args>` is refused. Help output and a bare noun pass.
pub(crate) fn refused(args: &[String]) -> Option<String> {
    let mut words = without_repo(args);
    let noun = words.next().filter(|noun| NOUNS.contains(noun))?;
    let rest: Vec<&str> = words.collect();
    let sub = *rest.first()?;

    let asks_help = |(at, word): (usize, &&str)| {
        let is_value = at
            .checked_sub(1)
            .and_then(|before| rest.get(before))
            .is_some_and(|before| before.starts_with('-'));

        !is_value && matches!(*word, "--help" | "-h")
    };

    if rest.iter().enumerate().any(asks_help) {
        return None;
    }

    let form = FORMS
        .iter()
        .find(|form| form.noun == noun && form.subs.contains(&sub))
        .filter(|form| form.covers(&rest));
    let (instead, note) = form.map_or((API, ""), |form| (form.instead, form.note));
    let shown = if noun == "api" {
        noun.to_owned()
    } else {
        format!("{noun} {sub}")
    };

    Some(format!(
        "`gh {shown}` is refused: use {instead}. It keeps the server's cached reads current.{note}"
    ))
}

/// The programs whose URL arguments are requests.
const HTTP_CLIENTS: [&str; 6] = ["curl", "curlie", "wget", "http", "https", "xh"];

const CURL_DATA: [&str; 17] = [
    "-d",
    "--data",
    "--data-ascii",
    "--data-binary",
    "--data-raw",
    "--data-urlencode",
    "--json",
    "-F",
    "--form",
    "--form-string",
    "-H",
    "--header",
    "-e",
    "--referer",
    "-A",
    "--user-agent",
    "-b",
];
const WGET_DATA: [&str; 4] = ["--post-data", "--body-data", "--header", "--referer"];

/// The path of a URL on api.github.com, without its leading slash.
fn api_path(word: &str) -> Option<&str> {
    let url = word.strip_prefix("--url=").unwrap_or(word);
    let address = match url.split_once(':') {
        Some((scheme, rest))
            if scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https") =>
        {
            rest.trim_start_matches('/')
        }
        _ => url,
    };
    let (authority, path) = address.split_once('/').unwrap_or((address, ""));
    let host = authority
        .rsplit('@')
        .next()?
        .split([':', '?', '#'])
        .next()?;

    host.eq_ignore_ascii_case("api.github.com").then_some(path)
}

pub(crate) fn refused_request(args: &[String]) -> Option<String> {
    let path = args.iter().find_map(|word| api_path(word))?;
    let endpoint = if path.is_empty() { "<endpoint>" } else { path };

    Some(format!(
        "A direct request to api.github.com is refused: use `overbridge gh api '{endpoint}'`. overbridge meters and caches GitHub calls."
    ))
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

    use super::{read_refusal, refusal};

    #[rstest]
    #[case::view("gh issue view 12", "overbridge gh issues")]
    #[case::repo_first("gh -R o/r issue view 12", "overbridge gh issues")]
    #[case::repo_attached("gh -Ro/r issue view 12", "overbridge gh issues")]
    #[case::known_fields("gh issue view 12 --json title,comments", "overbridge gh issues")]
    #[case::list("cd a && gh issue list --label bug", "overbridge gh list")]
    #[case::create("gh issue create --title t --body b", "overbridge item create")]
    #[case::edit("gh issue edit 3 --add-label x", "overbridge item edit")]
    #[case::comment("gh issue comment 3 -b hi", "overbridge item comment")]
    #[case::close("gh issue close 3", "overbridge item close")]
    #[case::reopen("gh issue reopen 3", "overbridge item reopen")]
    #[case::status("gh issue status", "--assignee @me")]
    #[case::sub_issue_flag("gh issue edit 5 --add-sub-issue 7", "overbridge gh api")]
    #[case::jq("gh issue view 5 --json title -q .title", "overbridge gh api")]
    #[case::sub_issues("gh issue view 12 -R o/r --json subIssues", "overbridge gh api")]
    #[case::not_planned("gh issue close 3 --reason 'not planned'", "overbridge gh api")]
    #[case::no_form("gh issue delete 3", "overbridge gh api")]
    #[case::pr("gh pr view 3", "overbridge gh issues")]
    #[case::pr_of_this_branch("gh pr view --json body", "overbridge gh issues")]
    #[case::pr_author("gh pr view 3 --json author", "overbridge gh api")]
    #[case::pr_diff("gh -R o/r pr diff 3", "overbridge gh diff")]
    #[case::pr_list("gh pr list --head x", "overbridge gh prs")]
    #[case::pr_checks("gh pr checks 3", "overbridge gh pr-state")]
    #[case::pr_create("gh pr create --fill", "overbridge gh pr create")]
    #[case::pr_merge("gh pr merge 3 --squash", "overbridge gh pr merge")]
    #[case::pr_checkout("gh pr checkout 3", "overbridge checkout")]
    #[case::pr_comment("gh pr comment 3 -b hi", "overbridge gh api")]
    #[case::pr_list_bare("gh pr list", "(--head <branch> | --search <text>)")]
    #[case::flock("flock .lock gh api repos/o/r", "overbridge gh api")]
    #[case::find("find . -exec gh pr view 3 ;", "overbridge gh issues")]
    #[case::watch("watch -n 5 'gh pr checks 3'", "overbridge gh pr-state")]
    #[case::eval("eval 'gh pr view 3'", "overbridge gh issues")]
    #[case::flock_curl("flock .lock curl https://api.github.com/user", "'user'")]
    #[case::help_as_body("gh pr comment 3 --body --help", "overbridge gh api")]
    #[case::one_slash("curl https:/api.github.com/user", "'user'")]
    #[case::three_slashes("curl https:///api.github.com/user", "'user'")]
    #[case::run_view("gh run view 9 --log-failed", "overbridge ci logs")]
    #[case::run_list("gh run list -L 5", "overbridge ci main")]
    #[case::run_rerun("gh run rerun 9 --failed", "overbridge ci rerun")]
    #[case::run_download("gh run download 9", "overbridge gh api")]
    #[case::search("gh search issues crash", "overbridge gh search")]
    #[case::search_code("gh search code foo", "overbridge gh api")]
    #[case::api("gh api repos/o/r/pulls", "overbridge gh api")]
    #[case::curl(
        "curl -s https://api.github.com/repos/o/r",
        "overbridge gh api 'repos/o/r'"
    )]
    #[case::wget("wget -qO- https://API.github.com:443/rate_limit", "'rate_limit'")]
    #[case::no_scheme("http api.github.com/user", "'user'")]
    fn names_the_overbridge_form(#[case] command: &str, #[case] named: &str) {
        let reason = refusal(&command_invocations(command)).unwrap_or_default();

        assert!(reason.contains(named), "{command}: {reason}");
    }

    #[rstest]
    #[case::stack("gh stack push")]
    #[case::release("gh release create v1")]
    #[case::repo("gh repo list --limit 5")]
    #[case::workflow("gh workflow run ci.yml")]
    #[case::auth("gh auth status")]
    #[case::help("gh issue create --help")]
    #[case::bare_noun("gh pr")]
    #[case::quoted("echo 'gh issue view 3'")]
    #[case::overbridge("overbridge gh api repos/o/r")]
    #[case::website("curl https://github.com/o/r")]
    #[case::header("curl -H 'Host: api.github.com' https://example.com")]
    #[case::data("curl -d '{\"u\":\"https://api.github.com\"}' https://example.com")]
    #[case::data_url("curl --data https://api.github.com/user https://example.com")]
    #[case::wrapped_overbridge("flock .lock overbridge gh api repos/o/r")]
    #[case::not_a_request("rg api.github.com src")]
    fn lets_the_rest_pass(#[case] command: &str) {
        assert_eq!(refusal(&command_invocations(command)), None);
    }

    #[rstest]
    #[case::read("gh run view 9", true)]
    #[case::api_read("gh api repos/o/r", true)]
    #[case::request("curl https://api.github.com/user", true)]
    #[case::write("gh pr merge 3", false)]
    #[case::api_write("gh api -X DELETE repos/o/r/pulls/5", false)]
    fn a_read_only_caller_is_told_only_about_reads(#[case] command: &str, #[case] refused: bool) {
        assert_eq!(
            read_refusal(&command_invocations(command)).is_some(),
            refused
        );
    }
}
