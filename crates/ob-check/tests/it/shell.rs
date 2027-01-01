//! `run_shell` against a temp root with a state file and a git worktree, running real commands.

use crate::support::Fixture;
use ob_check::{run_fmt, run_shell};
use ob_env::Env;
use pretty_assertions::assert_eq;
use rstest::rstest;

/// The exit and the lines `run_shell` logged, run from the repo's worktree.
fn shell(file: &Fixture, args: &[&str]) -> (i32, Vec<String>) {
    let vars = file.vars.clone();
    let env = Env::from_vars(
        |kind| vars.get(kind).cloned(),
        file.root().join("cq").join("app"),
        ob_provider_all::PROVIDERS.vocabulary(),
    )
    .unwrap();
    let words: Vec<String> = args.iter().map(|left| (*left).to_owned()).collect();
    let mut log = Vec::new();
    let exit = run_shell(&env, &words, &mut |line| log.push(line.to_owned()));

    (exit, log)
}

#[test]
fn the_command_runs_in_the_worktree_and_its_exit_code_is_ours() {
    let file = Fixture::new("");
    let out = file.root().join("out.txt");
    let script = format!("pwd > {}; exit 7", out.display());
    let (exit, log) = shell(&file, &["app", "--", "sh", "-c", &script]);

    assert_eq!(exit, 7);
    assert_eq!(log, Vec::<String>::new());
    assert_eq!(
        std::fs::read_to_string(out).unwrap().trim(),
        file.root().join("cq").join("app").to_string_lossy()
    );
}

#[test]
fn a_repo_with_an_enter_prefix_runs_the_command_through_it() {
    let file = Fixture::new("shell:\n  enter: env SHELLVAR=on\n");
    let out = file.root().join("out.txt");
    let script = format!("echo $SHELLVAR > {}", out.display());
    let (exit, _log) = shell(&file, &["app", "--", "sh", "-c", &script]);

    assert_eq!(exit, 0);
    assert_eq!(std::fs::read_to_string(out).unwrap(), "on\n");
}

#[test]
fn dir_moves_the_command_into_a_folder_of_the_worktree() {
    let file = Fixture::new("");
    std::fs::create_dir_all(file.root().join("cq").join("app").join("libs")).unwrap();
    let out = file.root().join("out.txt");
    let script = format!("pwd > {}", out.display());
    let (exit, _log) = shell(&file, &["app", "--dir", "libs", "--", "sh", "-c", &script]);

    assert_eq!(exit, 0);
    assert!(
        std::fs::read_to_string(out)
            .unwrap()
            .trim_end()
            .ends_with("/cq/app/libs")
    );
}

const USAGE: &str =
    "overbridge: usage: overbridge shell <repo> [--ws name] [--dir path] -- <cmd>...";

#[rstest]
#[case::no_command(&["app"], USAGE)]
#[case::nothing_after_the_cut(&["app", "--"], USAGE)]
#[case::no_repo(&["--", "true"], USAGE)]
#[case::two_repos(&["app", "web", "--", "true"], USAGE)]
#[case::unknown_repo(&["web", "--", "true"], "overbridge: web is not in cq")]
#[case::dir_outside(
    &["app", "--dir", "..", "--", "true"],
    "overbridge: --dir .. resolves to {root}/cq, outside app. Give a folder inside the repo, relative to its worktree (--dir libs/ui)"
)]
fn refusals_exit_1_with_the_text_typescript_fails_with(#[case] args: &[&str], #[case] said: &str) {
    let file = Fixture::new("");
    let want = said.replace("{root}", &file.root().to_string_lossy());
    let (exit, log) = shell(&file, args);

    assert_eq!((exit, log), (1, vec![want]));
}

/// The expected lines of a `shell` failure. Frozen: change only with a deliberate behaviour change.
#[rstest]
#[case::check_flag(&["app", "--force", "--", "true"], "overbridge: Unknown option '--force'. To specify a positional argument starting with a '-', place it at the end of the command after '--', as in '-- \"--force\"")]
#[case::unknown_flag(&["app", "--nope", "--", "true"], "overbridge: Unknown option '--nope'. To specify a positional argument starting with a '-', place it at the end of the command after '--', as in '-- \"--nope\"")]
#[case::short_flag(&["app", "-w", "x", "--", "true"], "overbridge: Unknown option '-w'. To specify a positional argument starting with a '-', place it at the end of the command after '--', as in '-- \"-w\"")]
#[case::missing_value(&["app", "--ws", "--", "true"], "overbridge: Option '--ws <value>' argument missing")]
fn what_typescript_words_is_worded_here(#[case] args: &[&str], #[case] said: &str) {
    let file = Fixture::new("");

    assert_eq!(shell(&file, args), (1, vec![said.to_owned()]));
}

#[test]
fn a_command_that_cannot_start_fails_with_exit_1() {
    let file = Fixture::new("");

    assert_eq!(
        shell(&file, &["app", "--", "no-such-program-here"]),
        (1, vec!["overbridge: cannot run no-such-program-here: No such file or directory (os error 2)".to_owned()])
    );
}

/// The exit and the lines `run_fmt` logged.
fn fmt(file: &Fixture, args: &[&str]) -> (i32, Vec<String>) {
    let vars = file.vars.clone();
    let env = Env::from_vars(
        |kind| vars.get(kind).cloned(),
        file.root().join("cq").join("app"),
        ob_provider_all::PROVIDERS.vocabulary(),
    )
    .unwrap();
    let words: Vec<String> = args.iter().map(|left| (*left).to_owned()).collect();
    let mut log = Vec::new();
    let exit = run_fmt(&env, &words, &mut |line| log.push(line.to_owned()));

    (exit, log)
}

#[test]
fn fmt_runs_the_configured_format_command_in_the_dev_shell() {
    let file = Fixture::new(
        "shell:\n  enter: env SHELLVAR=on\ncommands:\n  format: echo $SHELLVAR > out.txt && exit 3\n",
    );

    assert_eq!(fmt(&file, &["app"]), (3, Vec::new()));
    assert_eq!(
        std::fs::read_to_string(file.root().join("cq").join("app").join("out.txt")).unwrap(),
        "on\n"
    );
}

const FMT_USAGE: &str = "overbridge: usage: overbridge fmt <repo> [--ws name] [--dir path]";

#[rstest]
#[case::unset(&["app"], "overbridge: app has no `commands.format` in overbridge.yml")]
#[case::a_command(&["app", "--", "true"], FMT_USAGE)]
#[case::no_repo(&[], FMT_USAGE)]
fn fmt_refuses(#[case] args: &[&str], #[case] said: &str) {
    let file = Fixture::new("");

    assert_eq!(fmt(&file, args), (1, vec![said.to_owned()]));
}

#[test]
fn an_unreadable_state_fails_instead_of_falling_back() {
    let file = Fixture::new("");
    std::fs::write(file.meta().join("state.json"), "not json").unwrap();

    assert_eq!(
        shell(&file, &["app", "--", "true"]),
        (
            1,
            vec![
                "overbridge: the workspace state or the repo's config could not be read: state.json: expected ident at line 1 column 2".to_owned()
            ]
        )
    );
}
