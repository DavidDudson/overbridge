//! The guard's refusals that read the commands a line runs: waiting on CI, package runners, a wrapper around `overbridge`, a title over
//! the limit, and waiting on a check.
use ob_shellview::Vocabulary;
use std::sync::LazyLock;

use ob_shellview::js::{group, is_match, is_ws, re};
use ob_shellview::{Invocation, LONG_WAIT_SECONDS, ScriptWait, runner_in, script_wait};
use regress::Regex;

/// The question every refused wait puts to the user, so no session sits on a long one.
macro_rules! ask_about_wait {
    () => {
        "Waiting over 60 s on a result the user wants is their call: ask with AskUserQuestion (header `Waiting`, question `<what> is still running. What now?`), options in this order: `Wake me when it finishes` (recommended: `overbridge wait <workspace> --until <condition>`, such as run-done:<repo>/<workflow>@<ref>, or pr-passes:<pr> plus pr-broken:<pr>, then end the turn, and overbridge starts it again with the result), `Check again in 5 minutes` (`--until after:5m`, then end the turn), `Carry on without it` (start the next task). A subagent cannot ask: it reports what it waits on and ends. In an unattended run, ask nothing: end the turn where the PR watch covers the wait, else take `Wake me when it finishes`"
    };
}

/// Nothing waits on CI: an agent stops after the push and the watch takes every PR it owns.
pub(crate) const CI_WAIT_REASON: &str = concat!(
    "do not wait on CI. Push, make sure the PR is open and everything is pushed, then stop. If CI fails on any PR of this workspace (every layer of a stack), a conflict appears or a review bot comments, overbridge's watch brings the workspace back. To read the checks once, use `overbridge pr checks` (the `pr_checks` tool). ",
    ask_about_wait!()
);

/// `overbridge ci wait`, `gh pr checks --watch` and `gh run watch`.
pub(crate) fn waits_on_ci(calls: &[Invocation]) -> bool {
    calls.iter().any(|inv| {
        // `gh -R o/r pr checks`: drop the repo flag and its value
        let words: Vec<&str> = inv
            .args
            .iter()
            .enumerate()
            .filter(|(idx, arg)| {
                let before = idx
                    .checked_sub(1)
                    .and_then(|path| inv.args.get(path))
                    .map(String::as_str);

                !(matches!(arg.as_str(), "-R" | "--repo")
                    || matches!(before, Some("-R" | "--repo"))
                    || arg.starts_with("--repo="))
            })
            .map(|(_, arg)| arg.as_str())
            .collect();
        let word = |idx: usize| words.get(idx).copied();
        let ci_wait = matches!(inv.program.as_str(), "overbridge" | "ws")
            && word(0) == Some("ci")
            && word(1) == Some("wait");
        let checks_watch = inv.program == "gh"
            && word(0) == Some("pr")
            && word(1) == Some("checks")
            && words.contains(&"--watch");
        let run_watch = inv.program == "gh" && word(0) == Some("run") && word(1) == Some("watch");

        ci_wait || checks_watch || run_watch
    })
}

/// npx, bunx, pnpx or an equivalent.
pub(crate) fn runner_refusal(cmd: &str, vocabulary: Vocabulary) -> Option<String> {
    runner_in(cmd, vocabulary).map(|runner| format!("`{runner}` downloads and runs unpinned code. Use an installed tool (a package bin by name, or the repo's dev shell). If none fits, stop and ask the user."))
}

static PIPEFAIL: LazyLock<Regex> = LazyLock::new(|| re(r"\bpipefail\b", ""));
static SHELL_C: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"(?:^|[\s;&|(`])(?:ba|z|da|k)?sh\s+(?:-{1,2}\S+\s+|\+o\s+\S+\s+)*-[a-zA-Z]*c\b",
        "",
    )
});

const WRAPPER_REASON: [&str; 6] = [
    "do not wrap or pipe overbridge commands (no `set -o pipefail`, no `bash -c '...'`, no `| tail`/`| head`/`| rg`). The wrapper hides the exit code and the output overbridge already shapes.",
    "Call overbridge directly and use its own flags, which keep the command's exit code:",
    "  overbridge check <repo> --quiet -- <cmd>           one line on a pass, the last 40 lines on a failure",
    "  overbridge check <repo> --tail 30 -- <cmd>         only the last 30 lines",
    "  overbridge check <repo> --grep 'error|FAIL' -- <cmd>  only matching lines",
    "Other commands have native tools that return compact results (`pr_checks`, `pr_status`, `pr_context`, `status`, `history`). For another folder, give the path (`overbridge check <repo> --dir <path>`, `git -C <dir>`), not a `cd`.",
];

/// `set -o pipefail` and `bash -c '...'` wrappers hide the exit code and output of `overbridge`.
pub(crate) fn wrapper_refusal(view: &str, calls_overbridge: bool) -> Option<String> {
    (calls_overbridge && (is_match(&PIPEFAIL, view) || is_match(&SHELL_C, view)))
        .then(|| WRAPPER_REASON.join("\n"))
}

/// Longer PR titles and commit subjects are cut in lists, sidebars and `git log --oneline`.
const TITLE_MAX_UTF16: usize = 72;

fn too_long(what: &str, text: &str) -> String {
    let len = text.encode_utf16().count();

    format!(
        "{what} is {len} characters. Keep it to {TITLE_MAX_UTF16} or fewer (aim for 50). PR lists, the sidebar and `git log` cut a longer one. Put the detail in the body"
    )
}

/// `--flag value`, `--flag=value` or `-f value`. A word `claims` names takes the next one as its value.
fn flag_value<'a>(
    args: &'a [String],
    long: &str,
    short: &str,
    claims: impl Fn(&str) -> bool,
) -> Option<&'a str> {
    let unclaimed = args
        .iter()
        .enumerate()
        .scan(false, |value, (idx, arg)| {
            let is_value = std::mem::replace(value, false);
            *value = !is_value && (arg == long || arg == short || claims(arg));

            Some((!is_value).then_some((idx, arg)))
        })
        .flatten();

    unclaimed.into_iter().find_map(|(idx, arg)| {
        if arg == long || arg == short {
            Some(args.get(idx.saturating_add(1)).map(String::as_str))
        } else if let Some(value) = arg.strip_prefix(&format!("{long}=")) {
            Some(Some(value))
        } else if arg.len() > short.len() && !arg.starts_with("--") {
            arg.strip_prefix(short).map(Some)
        } else {
            None
        }
    })?
}

fn first_line(text: &str) -> &str {
    text.split('\n').next().unwrap_or_default()
}

/// A commit message read from a file (`-F`) is not checked.
pub(crate) fn title_refusal(calls: &[Invocation]) -> Option<String> {
    calls.iter().find_map(|inv| {
        let args = match inv.program.as_str() {
            "gh" => Some(inv.args.as_slice()),
            "overbridge" | "ws" | "ob" => crate::gh_write::own_gh(&inv.args),
            _ => None,
        };
        let title = args
            .filter(|args| {
                args.first().map(String::as_str) == Some("pr")
                    && matches!(args.get(1).map(String::as_str), Some("create" | "edit"))
            })
            .and_then(|args| {
                let verb = args.get(1).map_or("", String::as_str);

                flag_value(&inv.args, "--title", "-t", |word| {
                    crate::gh_write::takes_value(verb, word)
                })
            })
            .map(first_line)
            .filter(|text| text.encode_utf16().count() > TITLE_MAX_UTF16)
            .map(|text| too_long("the PR title", text));

        title.or_else(|| {
            (inv.program == "git" && inv.args.iter().any(|arg| arg == "commit"))
                .then(|| flag_value(&inv.args, "--message", "-m", |_| false))
                .flatten()
                .map(first_line)
                .filter(|str_val| str_val.encode_utf16().count() > TITLE_MAX_UTF16)
                .map(|str_val| too_long("the commit subject", str_val))
        })
    })
}

const CHECK_WAIT_REASON: &str = "do not wait on a check. `overbridge check` waits briefly for its turn, then keeps its place in the queue and delivers its result to this session when it ends. Run it in the foreground (no run_in_background). If it says it is queued, end your turn. Do not sleep, poll or read its output";
const CHECK_LOOP_REASON: &str = "do not run `overbridge check` inside a for, while or until loop. Each check waits for its turn in a shared queue, so a loop holds a Bash call for the sum of the waits. A retry loop requeues a check that already gave up (exit 75). Queue each check as its own call. If it says it is queued, end your turn";
const LONG_SLEEP_REASON: &str = concat!(
    "do not sleep 30s or more in a tool call. End your turn instead. overbridge delivers queued check results to this session. Its watch brings the session back when CI fails, a conflict appears or a review bot comments. For anything else use `overbridge wait <workspace> --until <condition>` (such as after:30m or pr-passes:<pr>). ",
    ask_about_wait!()
);
pub(crate) const SLEEP_LOOP_REASON: &str = concat!(
    "do not wait in a sleep loop. End your turn and let an event wake you: `overbridge wait <workspace> --until <condition>` (such as pr-passes:<pr>, main-passes:<repo> or after:30m), or the notification of a subagent or background command. For a server or GUI to be ready, use the `Monitor` tool or a background command that exits when it is ready. ",
    ask_about_wait!()
);
pub(crate) const WATCH_REASON: &str = concat!(
    "do not hold a call on a command that only watches (`tail -f`, `watch`, a followed log). Read what is there now (`tail -n`), bound it (`timeout 60 <cmd>`), or run it with the `Monitor` tool or in the background and end your turn. ",
    ask_about_wait!()
);
const LONG_SCRIPT_SLEEP_REASON: &str = concat!(
    "do not sleep 30s or more in a REPL script. End your turn and let an event wake you: `overbridge wait <workspace> --until <condition>` (such as after:30m or pr-passes:<pr>), or the notification of a subagent or background command. ",
    ask_about_wait!()
);

/// The `code` of a REPL call. Its `$` commands reach the Bash rules on their own.
pub(crate) fn script_wait_refusal(code: &str) -> Option<&'static str> {
    script_wait(code).map(|wait| match wait {
        ScriptWait::Loop => SLEEP_LOOP_REASON,
        ScriptWait::Long => LONG_SCRIPT_SLEEP_REASON,
    })
}

static SLEEP: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r#"(?:^|[;&|(\n`]|\b(?:do|then|else|until|while|if))\s*(?:\S*/)?sleep((?:\s+(?:'[\d.]+[smhd]?'|"[\d.]+[smhd]?"|[\d.]+[smhd]?))+)"#,
        "g",
    )
});
static CHECK: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"(?:^|[;&|(\n`]|\b(?:do|then|else|until|while|if))\s*(?:\S*/)?(?:overbridge|ws)\s+check\b",
        "",
    )
});
static LOOP: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"(?:^|[;&|(\n`])\s*(?:for\s+\S+\s+in|while|until)\b(?=[\s\S]*\bdo\b)",
        "",
    )
});
static TASK_OUTPUT: LazyLock<Regex> = LazyLock::new(|| re(r"/tasks/[\w.-]+\.output\b", ""));
static CHECK_QUEUE_PATH: LazyLock<Regex> =
    LazyLock::new(|| re(r"\.overbridge/(?:check-queue|check-wake)\b", ""));
static DURATION: LazyLock<Regex> = LazyLock::new(|| re(r"^([\d.]+)([smhd]?)$", ""));

fn sleep_args(view: &str) -> Vec<&str> {
    SLEEP
        .find_iter(view)
        .filter_map(|found| group(&found, view, 1))
        .collect()
}

/// `sleep 1m 30` summed in seconds; a word that is no duration adds nothing, an unparsable number makes the sum NaN as in JavaScript.
fn sleep_seconds(args: &str) -> f64 {
    args.split(is_ws)
        .filter(|word| !word.is_empty())
        .map(|word| word.trim_matches(|ch| ch == '\'' || ch == '"'))
        .filter_map(|word| {
            let found = DURATION.find(word)?;
            let name: f64 = group(&found, word, 1)?.parse().unwrap_or(f64::NAN);
            let unit = match group(&found, word, 2) {
                Some("m") => 60.0,
                Some("h") => 3600.0,
                Some("d") => 86400.0,
                _ => 1.0,
            };

            Some(name * unit)
        })
        .sum()
}

fn longest_sleep(view: &str) -> f64 {
    sleep_args(view)
        .into_iter()
        .map(sleep_seconds)
        .fold(0.0, |arg, elem| {
            if arg.is_nan() || elem.is_nan() {
                f64::NAN
            } else {
                arg.max(elem)
            }
        })
}

pub(crate) fn runs_check(view: &str) -> bool {
    is_match(&CHECK, view)
}

/// `view` is the command as `shellView` shows it.
pub(crate) fn check_wait_refusal(view: &str, background: bool) -> Option<&'static str> {
    let runs_check = is_match(&CHECK, view);
    let sleeps = !sleep_args(view).is_empty();
    let looped = is_match(&LOOP, view);

    if background && runs_check {
        return Some(CHECK_WAIT_REASON);
    }

    if sleeps && (is_match(&TASK_OUTPUT, view) || is_match(&CHECK_QUEUE_PATH, view)) {
        return Some(CHECK_WAIT_REASON);
    }

    if sleeps && looped && runs_check {
        return Some(CHECK_WAIT_REASON);
    }

    if looped && runs_check {
        return Some(CHECK_LOOP_REASON);
    }

    (longest_sleep(view) >= LONG_WAIT_SECONDS).then_some(LONG_SLEEP_REASON)
}

#[cfg(test)]
mod tests {
    const WORDS: Vocabulary = ob_provider_all::PROVIDERS.vocabulary();

    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use ob_shellview::command_invocations;

    use super::*;

    fn calls_of(cmd: &str) -> Vec<Invocation> {
        command_invocations(cmd, WORDS)
    }

    #[rstest]
    #[case::ci_wait("overbridge ci wait", true)]
    #[case::alias("ws ci wait", true)]
    #[case::checks_watch("gh pr checks 5 --watch", true)]
    #[case::repo_flag("gh -R o/r pr checks --watch", true)]
    #[case::run_watch("gh run watch 1", true)]
    #[case::checks("gh pr checks 5", false)]
    #[case::wrapped("timeout 9 gh run watch 1", true)]
    #[case::quoted("echo 'gh run watch 1'", false)]
    fn waits(#[case] cmd: &str, #[case] want: bool) {
        assert_eq!(waits_on_ci(&calls_of(cmd)), want, "{cmd}");
    }

    #[rstest]
    #[case::long_commit(&format!("git commit -m '{}'", "a".repeat(73)), true)]
    #[case::exact(&format!("git commit -m '{}'", "a".repeat(72)), false)]
    #[case::attached(&format!("git commit -m{}", "a".repeat(80)), true)]
    #[case::long_title(&format!("gh pr create --title '{}'", "a".repeat(80)), true)]
    #[case::equals(&format!("gh pr edit --title={}", "a".repeat(80)), true)]
    #[case::through_overbridge(&format!("overbridge gh pr create --in app --title '{}'", "a".repeat(80)), true)]
    #[case::body_only(&format!("git commit -m 'short\n\n{}'", "a".repeat(200)), false)]
    #[case::file("git commit -F msg.txt", false)]
    fn titles(#[case] cmd: &str, #[case] refused: bool) {
        assert_eq!(title_refusal(&calls_of(cmd)).is_some(), refused);
    }

    #[rstest]
    #[case::sleep("sleep 30", Some(LONG_SLEEP_REASON))]
    #[case::minutes("sleep 1m", Some(LONG_SLEEP_REASON))]
    #[case::short("sleep 5", None)]
    #[case::sum("sleep 20 20", Some(LONG_SLEEP_REASON))]
    #[case::loop_check(
        "for i in 1 2; do overbridge check app -- x; done",
        Some(CHECK_LOOP_REASON)
    )]
    #[case::poll(
        "while true; do sleep 5; overbridge check app -- x; done",
        Some(CHECK_WAIT_REASON)
    )]
    #[case::task_output("sleep 5; tail /x/tasks/abc.output", Some(CHECK_WAIT_REASON))]
    fn check_waits(#[case] view: &str, #[case] want: Option<&'static str>) {
        assert_eq!(check_wait_refusal(view, false), want);
    }

    #[test]
    fn a_background_check_is_refused() {
        assert_eq!(
            check_wait_refusal("overbridge check app -- x", true),
            Some(CHECK_WAIT_REASON)
        );
        assert_eq!(check_wait_refusal("ls", true), None);
    }

    #[test]
    fn a_wrapper_around_overbridge_is_refused() {
        assert!(wrapper_refusal("bash -c 'overbridge status'", true).is_some());
        assert!(
            wrapper_refusal("set -o pipefail; overbridge check app -- x | tail", true).is_some()
        );
        assert_eq!(wrapper_refusal("bash -c 'ls'", false), None);
        assert_eq!(wrapper_refusal("overbridge status", true), None);
    }

    #[test]
    fn a_package_runner_is_named() {
        assert_eq!(
            runner_refusal("npx foo", WORDS).as_deref(),
            Some(
                "`npx` downloads and runs unpinned code. Use an installed tool (a package bin by name, or the repo's dev shell). If none fits, stop and ask the user."
            )
        );
        assert_eq!(runner_refusal("ls", WORDS), None);
    }
}
