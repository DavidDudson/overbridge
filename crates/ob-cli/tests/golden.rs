//! The files in `tests/golden` are what `overbridge` prints over the fixture roots there (frozen; edit them by hand).

use std::path::{Path, PathBuf};

use ob_cli::{Env, GitCli, Outcome, PORTED, run};
use pretty_assertions::assert_eq;
use rstest::rstest;

fn golden() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden")
}

type Fallible<T = ()> = Result<T, Box<dyn std::error::Error>>;

fn env(root: &str, name: Option<&str>) -> Fallible<Env> {
    let root = golden().join(root).canonicalize()?;

    Ok(Env {
        cwd: golden(),
        root,
        name: name.map(str::to_owned),
        vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
    })
}

fn shown(env: &Env) -> Fallible<Outcome> {
    let cache = std::fs::read_to_string(env.root.join(".overbridge/worklist.json"))?;

    Ok(Outcome::Done(ob_cli::worklist::show(
        env,
        &GitCli,
        &serde_json::from_str(&cache)?,
    )))
}

fn native(env: &Env, args: &[&str]) -> Outcome {
    let args: Vec<String> = args.iter().map(|arg| (*arg).to_owned()).collect();

    run(env, &GitCli, &args)
}

fn want(file: &str) -> Fallible<Outcome> {
    Ok(Outcome::Done(std::fs::read_to_string(golden().join(file))?))
}

/// A golden with the fixture root's path written as `@ROOT@`, so the file holds on any machine.
fn want_rooted(file: &str, env: &Env) -> Fallible<Outcome> {
    let text = std::fs::read_to_string(golden().join(file))?;

    Ok(Outcome::Done(text.replace(
        "@ROOT@",
        env.root.to_str().ok_or("a UTF-8 root")?,
    )))
}

/// The golden cases over the `root` fixture: the arguments and the file holding the output.
const ROOT_CASES: &[(&[&str], &str)] = &[
    (&["status"], "status.txt"),
    (&["status", "--all"], "status.txt"),
    (&["status", "--json"], "status-json.txt"),
    (&["repo", "ls"], "repo-ls.txt"),
    (&["repo", "list"], "repo-ls.txt"),
];

/// The golden cases over the `config-root` fixture: the key and the file.
const CONFIG_CASES: &[(&str, &str)] = &[
    ("commands.test", "config-get-string.txt"),
    ("commands", "config-get-map.txt"),
];

/// The golden cases over the `worklist-root` and wide fixtures. The wide one has float priorities,
/// keys that sort differently by UTF-16 than by byte, a non-ASCII remote under a root `owners`
/// layer, and flags after `show`, which are ignored.
#[rstest]
#[case::plain("worklist-root", "worklist-show.txt")]
#[case::wide("worklist-wide-root", "worklist-show-wide.txt")]
fn worklist_show_prints_what_typescript_prints(#[case] root: &str, #[case] file: &str) {
    assert_eq!(
        shown(&env(root, None).unwrap()).unwrap(),
        want(file).unwrap()
    );
}

#[test]
fn root_commands_print_what_typescript_prints() {
    for (args, file) in ROOT_CASES {
        assert_eq!(
            native(&env("root", None).unwrap(), args),
            want(file).unwrap(),
            "{args:?}"
        );
    }
}

/// The golden cases over the `ext-root` fixture (its config names the `exts` folder).
const EXT_CASES: &[(&[&str], &str)] = &[
    (&["ext", "list"], "ext-list.txt"),
    (&["ext", "loop-item", "plan"], "ext-loop-item-plan.txt"),
    (
        &["ext", "loop-item", "read-item"],
        "ext-loop-item-read-item.txt",
    ),
    (&["ext", "other", "plan"], "ext-other-plan.txt"),
    (&["ext", "all", "plan"], "ext-all-plan.txt"),
    (&["ext", "loop-item", "missing"], "ext-none.txt"),
];

#[test]
fn ext_prints_what_typescript_prints() {
    let env = env("ext-root", None).unwrap();

    for (args, file) in EXT_CASES {
        assert_eq!(
            native(&env, args),
            want_rooted(file, &env).unwrap(),
            "{args:?}"
        );
    }
}

#[test]
fn config_get_prints_what_typescript_prints() {
    let env = env("config-root", None).unwrap();
    let app = env.root.join("ws/app");

    for (key, file) in CONFIG_CASES {
        assert_eq!(
            native(&env, &["config", "get", key, app.to_str().unwrap()]),
            want(file).unwrap(),
            "{key}"
        );
    }
}

/// `config show` and `check` print the document on stdout and the "from" note on stderr.
#[test]
fn config_show_and_check_print_what_typescript_prints() -> Fallible<()> {
    let env = env("config-root", None)?;
    let app = env.root.join("ws/app");
    let app = app.to_str().ok_or("a UTF-8 path")?;
    let root = env.root.to_str().ok_or("a UTF-8 root")?;
    let rooted = |file: &str| -> Fallible<String> { Ok(want_text(file)?.replace("@ROOT@", root)) };

    assert_eq!(
        native(&env, &["config", "show", app]),
        Outcome::Logged {
            stdout: want_text("config-show.txt")?,
            stderr: rooted("config-show-note.txt")?,
        }
    );
    assert_eq!(
        native(&env, &["config", "check", app]),
        Outcome::Logged {
            stdout: String::new(),
            stderr: rooted("config-check-note.txt")?,
        }
    );

    Ok(())
}

/// An unset key and a bad subcommand fail with their messages.
#[rstest]
#[case::unset_key(&["config", "get", "guard.nope"], "guard.nope is not set")]
#[case::unknown_subcommand(&["config", "nope"], "usage: overbridge config check|show|get|set [path]")]
#[case::get_without_key(&["config", "get"], "usage: overbridge config get <key> [path]")]
fn config_failures_are_the_message(#[case] args: &[&str], #[case] message: &str) {
    assert_eq!(
        native(&env("config-root", None).unwrap(), args),
        Outcome::Failed(message.to_owned())
    );
}

fn want_text(file: &str) -> Fallible<String> {
    Ok(std::fs::read_to_string(golden().join(file))?)
}

/// The golden cases of `logs`: the fixture root, the arguments and the file. The `logs-root` files carry the write times
/// set by `stamp_logs` (far ahead of now, so `ls` prints `0s ago`).
const LOGS_CASES: &[(&str, &[&str], &str)] = &[
    ("logs-root", &["logs", "ls"], "logs-ls.txt"),
    ("logs-root", &["logs", "tail"], "logs-tail.txt"),
    (
        "logs-root",
        &["logs", "tail", "server", "--lines", "3"],
        "logs-tail-server-3.txt",
    ),
    (
        "logs-root",
        &["logs", "tail", "server", "--level", "warn"],
        "logs-tail-server-warn.txt",
    ),
    (
        "logs-root",
        &["logs", "tail", "-n", "2", "--level", "error"],
        "logs-tail-n2-error.txt",
    ),
    (
        "logs-root",
        &["logs", "tail", "nosuch"],
        "logs-tail-none.txt",
    ),
    (
        "logs-root",
        &["logs", "path", "server"],
        "logs-path-server.txt",
    ),
    ("logs-root", &["logs", "path"], "logs-path.txt"),
    (
        "logs-root",
        &["logs", "path", "nosuch"],
        "logs-path-none.txt",
    ),
    ("root", &["logs", "ls"], "logs-ls-empty.txt"),
    ("root", &["logs", "tail"], "logs-tail-empty.txt"),
    (
        "root",
        &["logs", "tail", "server"],
        "logs-tail-empty-component.txt",
    ),
    ("root", &["logs", "path"], "logs-path-empty.txt"),
];

/// Seconds after 2100-01-01 that each `logs-root` file was last written.
const LOG_STAMPS: &[(&str, u64)] = &[
    ("server.s1.1.log", 0),
    ("server.s1.2.log", 60),
    ("sidebar-pane.s2.1.log", 30),
    ("cli.s3.1.log", 10),
];

fn stamp_logs() -> Fallible {
    let logs = golden().join("logs-root/.overbridge/logs");

    for (name, secs) in LOG_STAMPS {
        let at = std::time::UNIX_EPOCH
            .checked_add(std::time::Duration::from_secs(
                4_102_444_800_u64.saturating_add(*secs),
            ))
            .ok_or("a log stamp past the end of time")?;

        std::fs::File::options()
            .write(true)
            .open(logs.join(name))?
            .set_modified(at)?;
    }

    Ok(())
}

#[test]
fn logs_print_what_typescript_prints() {
    stamp_logs().unwrap();

    for (root, args, file) in LOGS_CASES {
        let env = env(root, None).unwrap();

        assert_eq!(
            native(&env, args),
            want_rooted(file, &env).unwrap(),
            "{args:?}"
        );
    }
}

/// The golden cases of `automation`: the fixture root, the arguments and the file. Its entries are dated 2100, inside any
/// retention.
const AUTOMATION_CASES: &[(&str, &[&str], &str)] = &[
    ("automation-root", &["automation"], "automation.txt"),
    (
        "automation-root",
        &["automation", "--limit", "1"],
        "automation-page.txt",
    ),
    (
        "automation-root",
        &["automation", "--outcome", "failed", "--json"],
        "automation-failed.json",
    ),
    ("root", &["automation"], "automation-empty.txt"),
];

/// Give the files a write time after their entries, as a real log has.
fn stamp_automation() -> Fallible {
    let dir = golden().join("automation-root/.overbridge/automation");
    let at = std::time::UNIX_EPOCH
        .checked_add(std::time::Duration::from_secs(4_102_445_000))
        .ok_or("a stamp past the end of time")?;

    for name in ["events.0000000001.jsonl", "idle.0000000001.jsonl"] {
        std::fs::File::options()
            .write(true)
            .open(dir.join(name))?
            .set_modified(at)?;
    }

    Ok(())
}

#[test]
fn automation_prints_the_log_newest_first() {
    stamp_automation().unwrap();

    for (root, args, file) in AUTOMATION_CASES {
        let env = env(root, None).unwrap();

        assert_eq!(native(&env, args), want(file).unwrap(), "{args:?}");
    }
}

/// The golden cases of `help` (recorded with no external subcommands on `PATH`) and `native-tools`.
const HELP_CASES: &[(&[&str], &str)] = &[
    (&["help"], "help.txt"),
    (&["-h"], "help.txt"),
    (&["--help"], "help.txt"),
    (&[], "help.txt"),
    (&["native-tools", "ls"], "native-tools-ls.txt"),
    (&["native-tools", "md"], "native-tools-md.txt"),
];

#[test]
fn help_and_native_tools_print_what_typescript_prints() {
    for (args, file) in HELP_CASES {
        let Outcome::Done(text) = want(file).unwrap() else {
            panic!("{file} is not a finished outcome")
        };

        if args.starts_with(&["native-tools"]) {
            assert_eq!(
                native(&env("root", None).unwrap(), args),
                Outcome::Done(text),
                "{args:?}"
            );
        } else {
            // the process's PATH may hold an `overbridge-<name>` that adds a section the golden lacks
            let Outcome::Done(got) = native(&env("root", None).unwrap(), args) else {
                panic!("{args:?} fell back")
            };

            assert!(got.starts_with(&text), "{args:?}");
            assert_eq!(ob_cli::help::text("", false), text, "{args:?}");
        }
    }

    let json =
        std::fs::read_to_string(golden().join("../../../../proto/native-tools.json")).unwrap();

    assert_eq!(
        native(&env("root", None).unwrap(), &["native-tools", "json"]),
        Outcome::Done(json)
    );
}

/// The usage error of `native-tools`: `overbridge: <message>` on stderr, exit 1.
#[rstest]
#[case::coverage_hours(&["native-tools", "coverage", "--hours", "0"])]
#[case::no_subcommand(&["native-tools"])]
#[case::extra_word(&["native-tools", "ls", "x"])]
#[case::unknown_subcommand(&["native-tools", "nope"])]
fn native_tools_usage_errors_fail_with_the_usage(#[case] args: &[&str]) {
    assert_eq!(
        native(&env("root", None).unwrap(), args),
        Outcome::Failed(
            "usage: overbridge native-tools ls|md|json\n       overbridge native-tools coverage [--hours n]"
                .to_owned()
        )
    );
}

/// The usage and name errors of `ext`: `overbridge: <message>` on stderr, exit 1.
#[rstest]
#[case::usage(&["ext"], "usage: overbridge ext <skill> <phase> | overbridge ext list")]
#[case::phase_missing(&["ext", "loop-item"], "usage: overbridge ext <skill> <phase> | overbridge ext list")]
#[case::bad_skill(&["ext", "Bad", "plan"], "invalid skill name 'Bad'")]
#[case::bad_phase(&["ext", "x", "Bad Phase"], "invalid phase name 'Bad Phase'")]
fn ext_errors_fail_with_the_message(#[case] args: &[&str], #[case] message: &str) {
    assert_eq!(
        native(&env("ext-root", None).unwrap(), args),
        Outcome::Failed(message.to_owned())
    );
}

#[test]
fn a_guess_answer_with_no_words_is_refused() {
    let out = native(&env("root", None).unwrap(), &["worklist", "guess"]);

    assert_eq!(
        out,
        Outcome::Failed(
            "usage: overbridge worklist guess <blocked> <blocker> link|not-blocked [<blocked-url> <blocker-url>]".to_owned()
        )
    );
}

#[test]
fn a_level_mapping_with_no_words_is_refused() {
    let out = native(&env("root", None).unwrap(), &["worklist", "levels"]);

    assert_eq!(
        out,
        Outcome::Failed("usage: overbridge worklist levels <mapping-json>".to_owned())
    );
}

/// A command added to `PORTED` needs a golden case.
#[test]
fn every_ported_command_has_a_golden_case() {
    let cased: Vec<Vec<&str>> = ROOT_CASES
        .iter()
        .map(|(args, _)| args.to_vec())
        .chain(CONFIG_CASES.iter().map(|_| vec!["config", "get"]))
        .chain(std::iter::once(vec!["config", "show"]))
        .chain(EXT_CASES.iter().map(|(args, _)| args.to_vec()))
        .chain(LOGS_CASES.iter().map(|(_, args, _)| args.to_vec()))
        .chain(AUTOMATION_CASES.iter().map(|(_, args, _)| args.to_vec()))
        .chain(HELP_CASES.iter().map(|(args, _)| args.to_vec()))
        .chain(std::iter::once(vec!["native-tools", "json"]))
        .chain(std::iter::once(vec!["worklist", "guess"]))
        .chain(std::iter::once(vec!["worklist", "levels"]))
        .collect();
    let missing: Vec<&&[&str]> = PORTED
        .iter()
        .filter(|words| !cased.iter().any(|arg| arg.starts_with(words)))
        .collect();

    assert_eq!(missing, Vec::<&&[&str]>::new());
}

#[rstest]
#[case::repo_add(&["repo", "add", "x", "y"])]
#[case::worklist_refresh(&["worklist", "refresh"])]
#[case::worklist_show(&["worklist", "show"])]
#[case::help_word(&["help", "me"])]
fn what_it_cannot_answer_is_left_to_typescript(#[case] args: &[&str]) {
    assert_eq!(native(&env("root", None).unwrap(), args), Outcome::Fallback);
}

#[rstest]
#[case::no_subcommand(&["logs"])]
#[case::ls_component(&["logs", "ls", "server"])]
#[case::zero_lines(&["logs", "tail", "--lines", "0"])]
#[case::lines_not_a_number(&["logs", "tail", "--lines", "abc"])]
#[case::bad_level(&["logs", "tail", "--level", "loud"])]
#[case::unknown_flag(&["logs", "tail", "--other"])]
#[case::two_components(&["logs", "tail", "a", "b"])]
#[case::unknown_subcommand(&["logs", "nope"])]
fn logs_usage_errors_fail_with_the_usage_line(#[case] args: &[&str]) {
    assert_eq!(
        native(&env("root", None).unwrap(), args),
        Outcome::Failed("usage: overbridge logs ls | tail [component] [--lines n] [--level error|warn|info|debug] | path [component]".to_owned())
    );
}

#[test]
fn a_line_count_in_exponent_form_is_a_number() {
    assert_eq!(
        native(
            &env("root", None).unwrap(),
            &["logs", "tail", "--lines", "1e1"]
        ),
        Outcome::Done("no logs yet\n".to_owned())
    );
}

#[rstest]
#[case::table(&["status"], "facts-status.txt")]
#[case::json(&["status", "--json"], "facts-status-json.txt")]
fn status_labels_blocks_proposals_and_lsp_as_typescript_does(
    #[case] args: &[&str],
    #[case] file: &str,
) {
    assert_eq!(
        native(&env("status-facts-root", None).unwrap(), args),
        want(file).unwrap()
    );
}

/// The output for each of these, worded as Node's `parseArgs` words it.
#[rstest]
#[case::long(&["status", "--bogus"], "Unknown option '--bogus'. To specify a positional argument starting with a '-', place it at the end of the command after '--', as in '-- \"--bogus\"")]
#[case::long_with_value(&["status", "--bogus=1"], "Unknown option '--bogus'. To specify a positional argument starting with a '-', place it at the end of the command after '--', as in '-- \"--bogus\"")]
#[case::short(&["status", "-x"], "Unknown option '-x'. To specify a positional argument starting with a '-', place it at the end of the command after '--', as in '-- \"-x\"")]
#[case::short_in_a_cluster(&["status", "-ax"], "Unknown option 'x'. To specify a positional argument starting with a '-', place it at the end of the command after '--', as in '-- \"x\"")]
#[case::all_with_value(&["status", "--all=1"], "Option '-a, --all' does not take an argument")]
#[case::json_with_empty_value(&["status", "--json="], "Option '--json' does not take an argument")]
fn status_words_option_errors_as_parse_args_does(#[case] args: &[&str], #[case] message: &str) {
    assert_eq!(
        native(&env("root", None).unwrap(), args),
        Outcome::Failed(message.to_owned())
    );
}

#[test]
fn status_ignores_positionals_and_what_follows_a_double_dash() {
    let env = env("root", None).unwrap();

    assert_eq!(
        native(&env, &["status", "word", "--", "--bogus"]),
        want("status.txt").unwrap()
    );
}

#[rstest]
#[case::bad_json("{nope", "state.json: invalid JSON")]
#[case::not_a_mapping("[]", "state.json: expected a mapping")]
#[case::workspaces_not_a_mapping(r#"{"workspaces":[]}"#, "state.json: workspaces is not a mapping")]
#[case::record_not_a_mapping(
    r#"{"workspaces":{"a":5}}"#,
    "state.json: workspace 'a' is not a mapping"
)]
#[case::repos_of_the_wrong_type(
    r#"{"workspaces":{"a":{"repos":"x"}}}"#,
    "state.json: workspace 'a' has a repos of the wrong type"
)]
fn status_words_a_state_file_it_cannot_use(#[case] state: &str, #[case] message: &str) {
    let dir = tempfile::tempdir().unwrap();
    let meta = dir.path().join(".overbridge");
    std::fs::create_dir_all(&meta).unwrap();
    std::fs::write(meta.join("state.json"), state).unwrap();
    let env = Env {
        root: dir.path().to_path_buf(),
        cwd: dir.path().to_path_buf(),
        name: None,
        vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
    };
    let Outcome::Failed(got) = native(&env, &["status"]) else {
        panic!("status did not fail");
    };

    assert!(got.starts_with(message), "{got}");
}

#[test]
fn status_names_a_bound_workspace_the_state_lacks() {
    assert_eq!(
        native(&env("root", Some("nope")).unwrap(), &["status"]),
        Outcome::Failed("no workspace 'nope'".to_owned())
    );
}

#[test]
fn a_bound_workspace_lists_only_itself_and_is_starred() {
    let out = native(&env("root", Some("ws10")).unwrap(), &["status"]);
    let Outcome::Done(text) = out else {
        panic!("status was not answered natively");
    };

    assert_eq!(
        text.lines().nth(1).map(|line| line.starts_with("ws10*")),
        Some(true)
    );
    assert_eq!(text.lines().count(), 2);
}
