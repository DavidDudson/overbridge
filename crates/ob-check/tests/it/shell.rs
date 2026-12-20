//! `run_shell` against a temp root with a state file and a git worktree, running real commands.

use crate::support::Fixture;
use ob_check::{Exit, run_shell};
use ob_cli::Env;
use pretty_assertions::assert_eq;
use rstest::rstest;

/// The exit and the lines `run_shell` logged, run from the repo's worktree.
fn shell(file: &Fixture, args: &[&str]) -> (Exit, Vec<String>) {
    let vars = file.vars.clone();
    let env = Env::from_vars(
        |kind| vars.get(kind).cloned(),
        file.root().join("cq").join("app"),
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

    assert_eq!(exit, Exit::Code(7));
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

    assert_eq!(exit, Exit::Code(0));
    assert_eq!(std::fs::read_to_string(out).unwrap(), "on\n");
}

#[test]
fn dir_moves_the_command_into_a_folder_of_the_worktree() {
    let file = Fixture::new("");
    std::fs::create_dir_all(file.root().join("cq").join("app").join("libs")).unwrap();
    let out = file.root().join("out.txt");
    let script = format!("pwd > {}", out.display());
    let (exit, _log) = shell(&file, &["app", "--dir", "libs", "--", "sh", "-c", &script]);

    assert_eq!(exit, Exit::Code(0));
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
    "overbridge: --dir .. resolves to {root}/cq, outside app: give a folder inside the repo, relative to its worktree (--dir libs/ui)"
)]
fn refusals_exit_1_with_the_text_typescript_fails_with(#[case] args: &[&str], #[case] said: &str) {
    let file = Fixture::new("");
    let want = said.replace("{root}", &file.root().to_string_lossy());
    let (exit, log) = shell(&file, args);

    assert_eq!((exit, log), (Exit::Code(1), vec![want]));
}

/// The lines `bun src/cli.ts shell <args>` failed with, recorded before the TypeScript arm was deleted.
#[rstest]
#[case::check_flag(&["app", "--force", "--", "true"], "overbridge: Unknown option '--force'. To specify a positional argument starting with a '-', place it at the end of the command after '--', as in '-- \"--force\"")]
#[case::unknown_flag(&["app", "--nope", "--", "true"], "overbridge: Unknown option '--nope'. To specify a positional argument starting with a '-', place it at the end of the command after '--', as in '-- \"--nope\"")]
#[case::short_flag(&["app", "-w", "x", "--", "true"], "overbridge: Unknown option '-w'. To specify a positional argument starting with a '-', place it at the end of the command after '--', as in '-- \"-w\"")]
#[case::missing_value(&["app", "--ws", "--", "true"], "overbridge: Option '--ws <value>' argument missing")]
fn what_typescript_words_is_worded_here(#[case] args: &[&str], #[case] said: &str) {
    let file = Fixture::new("");

    assert_eq!(shell(&file, args), (Exit::Code(1), vec![said.to_owned()]));
}

#[test]
fn a_command_that_cannot_start_is_refused() {
    let file = Fixture::new("");
    let (exit, log) = shell(&file, &["app", "--", "no-such-program-here"]);

    assert_eq!(exit, Exit::Code(1));
    assert_eq!(log.len(), 1);
    assert!(
        log[0].starts_with("overbridge: no-such-program-here: "),
        "{log:?}"
    );
}
