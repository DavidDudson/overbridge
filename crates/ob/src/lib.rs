//! The dispatcher behind the `ob` binary: a pure function over the registry of ported commands says whether `ob` owns a command.
//!
//! Porting a command only adds a registry row.

pub mod providers;
pub mod sections;

use std::ffi::OsString;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Route {
    External,
    Rust,
}

/// The leading words, such as `["status"]`.
pub type Ported = &'static [&'static str];

/// The read-only commands `ob-cli` serves.
pub const PORTED: &[Ported] = ob_cli::PORTED;

fn is_ported(ported: &[Ported], args: &[OsString]) -> bool {
    ported.iter().any(|words| {
        // the empty row is a bare `ob`, not a prefix of every command
        (words.is_empty() == args.is_empty())
            && args.len() >= words.len()
            && words.iter().zip(args).all(|(ws, arg)| arg == ws)
    })
}

/// The command's words as a route table names them, so no argument value (a repo, a branch) becomes part of the
/// caller in `history --by gh`. A command in no table is its first word.
#[must_use]
pub fn caller_name(args: &[OsString]) -> String {
    let tables = [
        PORTED, FIND, ANSWERS, CLIENTS, WORK, LIFE, REQUEST, TOP, GUARD, PROPOSE, PROPOSE_UI, MODS,
        MIGRATE, DAEMON, SANDBOX, SERVER, VERDICTS,
    ];
    // `gh` and `artifacts` are one route each; their reads are named too, so the ledger and a refusal tell them apart
    let reads: &[Ported] = &[
        &["gh", "issues"],
        &["gh", "pr-state"],
        &["gh", "linked"],
        &["gh", "prs"],
        &["gh", "search"],
        &["gh", "api"],
        &["gh", "diff"],
        &["artifacts", "ls"],
        &["artifacts", "view"],
    ];
    let words = tables
        .into_iter()
        .chain([reads])
        .flatten()
        // the empty row is a bare `ob`, which every command would match
        .filter(|words| {
            !words.is_empty() && args.len() >= words.len() && words.iter().zip(args).all(|(word, arg)| arg == word)
        })
        .map(|words| words.len())
        .max()
        .unwrap_or(1);

    args.iter()
        .take(words)
        .filter_map(|arg| arg.to_str())
        .collect::<Vec<_>>()
        .join(" ")
}

/// `External` is an external subcommand or an unknown one.
#[must_use]
pub fn route(ported: &[Ported], args: &[OsString]) -> Route {
    if is_ported(ported, args) {
        Route::Rust
    } else {
        Route::External
    }
}

pub const FIND: &[Ported] = &[&["find"]];

/// The work list answers the user gives in the window, saved by `ob-refresh` and printed as text.
pub const ANSWERS: &[Ported] = &[&["worklist", "guess"], &["worklist", "levels"]];

/// Run with stdout, stderr and exit code: the change blocks left to judge and the verdicts on them.
pub const VERDICTS: &[Ported] = &[&["diff", "blocks"], &["diff", "judge"]];

/// Run with the process's stdout, stderr and exit code, not as text in and text out: `ob check`.
pub const CLIENTS: &[Ported] = &[
    &["check"],
    &["shell"],
    &["fmt"],
    &["worklist", "show"],
    &["worklist", "refresh"],
    &["top", "refresh"],
    &["explore", "shell"],
    &["prs", "refresh"],
    &["reviews", "refresh"],
];

/// Run with stdout, stderr and exit code: `whoami`, `phase`, `ahead`.
pub const WORK: &[Ported] = ob_work::ROUTES;

/// Run with stderr and exit code: the workspace lifecycle, `release`, `cleanup mark`.
pub const LIFE: &[Ported] = ob_life::ROUTES;

/// Run with stdout, stderr and exit code: `request`.
pub const REQUEST: &[Ported] = ob_request_cmd::ROUTES;

/// Run with stdout, stderr and exit code: `top run` and `top menu`.
pub const TOP: &[Ported] = ob_top_run::ROUTES;

/// Run with stdout, stderr and exit code: `guard ls` and `guard show`.
pub const GUARD: &[Ported] = ob_guardprop::ROUTES;

/// Run with stdout, stderr and exit code: `propose add`, `update`, `status`, `clear`.
pub const PROPOSE: &[Ported] = ob_propose::ROUTES;

/// `propose-ui decide`.
pub const PROPOSE_UI: &[Ported] = ob_propose_ui::ROUTES;

/// Run with stdout, stderr and exit code: `mods` and `upgrade`.
pub const MODS: &[Ported] = ob_mods::ROUTES;

/// Run with stdout, stderr and exit code.
pub const MIGRATE: &[Ported] = ob_migrate::ROUTES;

/// Whether pending migrations are applied before `args` run. Never a hook's command, which must stay fast and change
/// nothing, nor one that runs the migrations itself.
#[must_use]
pub fn migrates_first(args: &[OsString]) -> bool {
    !args.first().is_some_and(|first| {
        ["hook", "guard", "migrate", "upgrade"]
            .iter()
            .any(|word| first == word)
    })
}

/// The daemon-owned commands, run with stdout, stderr and exit code: `priority`.
pub const DAEMON: &[Ported] = obd_cmd::ROUTES;

/// Answered from the sandbox event files: `sandbox summary|events|suggest`.
pub const SANDBOX: &[Ported] = &[&["sandbox"]];

/// Run with stdout, stderr and exit code: `server` and `serve`.
pub const SERVER: &[Ported] = obd_client::SERVER_ROUTES;

/// Exactly `mcp`: the stdio tool server `ob` serves itself.
#[must_use]
pub fn is_mcp(args: &[OsString]) -> bool {
    matches!(args, [word] if word == "mcp")
}

/// What a command line does before it is routed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Front {
    /// Route it as written.
    Run,
    /// A bare `overbridge`: run `up`, which opens the window.
    Window,
    /// A terminal pane, which the window replaces: refuse it.
    Pane,
    /// A command only a person at a terminal called, which the window replaces: refuse it.
    Removed,
}

/// The window is the only interface: a bare `overbridge` opens it and no pane runs. From the next major release, a
/// command no agent, hook, skill, script or window action calls does not run either.
#[must_use]
pub fn front(args: &[OsString], next_major: bool) -> Front {
    let words: Vec<&str> = args
        .iter()
        .map(|arg| arg.to_str().unwrap_or_default())
        .collect();

    match words.as_slice() {
        [] => Front::Window,
        [
            "claude" | "keys" | "layout" | "local-review-pane" | "sidebar" | "turns" | "widths",
            ..,
        ]
        | [
            "explore" | "perf" | "prs" | "requests" | "reviews" | "top" | "worklist" | "propose-ui",
        ]
        | ["artifacts", "viewer", ..]
        | ["diff", "pane" | "viewer", ..]
        | ["explore", "panel", ..]
        | ["top", "press", ..] => Front::Pane,
        ["top", flag, ..] if flag.starts_with("--ws") => Front::Pane,
        // `decide` is how the window answers a proposal
        ["propose-ui", word, ..] if *word != "decide" => Front::Pane,
        _ if !next_major => Front::Run,
        // resume is the manual recovery for processes a pressure pass stopped
        ["reclaim", "resume", ..] => Front::Run,
        ["priority" | "reclaim" | "sandbox" | "usage", ..]
        | ["decorators" | "diff"]
        | ["decorators", "ls", ..]
        | ["artifacts", "ls" | "view", ..]
        | ["explore", "sync" | "shell", ..]
        | ["guard", "apply" | "reject", ..]
        | ["propose", "open", ..]
        | ["request", "approve" | "deny" | "ls" | "show", ..]
        | ["watch", "rm", ..] => Front::Removed,
        ["diff", flag, ..] if flag.starts_with('-') => Front::Removed,
        _ => Front::Run,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    #[rstest]
    #[case::a_grouped_command(&["pr", "checks", "web"], "pr checks")]
    #[case::an_argument_is_not_a_word(&["checkout", "web", "main"], "checkout")]
    #[case::an_unlisted_command_is_its_first_word(&["nope", "x"], "nope")]
    #[case::a_gh_read_keeps_its_name(&["gh", "pr-state", "12"], "gh pr-state")]
    #[case::an_artifacts_read_keeps_its_name(&["artifacts", "view", "p1"], "artifacts view")]
    fn a_caller_is_named_by_its_route(#[case] args: &[&str], #[case] expected: &str) {
        let args: Vec<OsString> = args.iter().map(OsString::from).collect();

        assert_eq!(caller_name(&args), expected);
    }

    fn args(words: &[&str]) -> Vec<OsString> {
        words.iter().map(OsString::from).collect()
    }

    #[rstest]
    #[case::bare(&[], Front::Window)]
    #[case::sidebar(&["sidebar"], Front::Pane)]
    #[case::worklist_pane(&["worklist"], Front::Pane)]
    #[case::worklist_text(&["worklist", "show"], Front::Run)]
    #[case::prs_pane(&["prs"], Front::Pane)]
    #[case::prs_act(&["prs", "act", "merge"], Front::Run)]
    #[case::reviews_refresh(&["reviews", "refresh"], Front::Run)]
    #[case::top_pane(&["top"], Front::Pane)]
    #[case::top_of_a_workspace(&["top", "--ws", "w1"], Front::Pane)]
    #[case::top_press(&["top", "press", "a"], Front::Pane)]
    #[case::top_refresh(&["top", "refresh", "--ws", "w1"], Front::Run)]
    #[case::top_run(&["top", "run", "deploy"], Front::Run)]
    #[case::diff_pane(&["diff", "pane", "--ws", "w1"], Front::Pane)]
    #[case::diff_print(&["diff"], Front::Removed)]
    #[case::diff_stats(&["diff", "--stats"], Front::Removed)]
    #[case::diff_focus(&["diff", "focus", "a.rs"], Front::Run)]
    #[case::diff_patch(&["diff", "patch", "w1"], Front::Run)]
    #[case::artifacts_viewer(&["artifacts", "viewer"], Front::Pane)]
    #[case::artifacts_add(&["artifacts", "add"], Front::Run)]
    #[case::priority(&["priority", "apply"], Front::Removed)]
    #[case::reclaim(&["reclaim"], Front::Removed)]
    #[case::reclaim_resume(&["reclaim", "resume"], Front::Run)]
    #[case::usage(&["usage"], Front::Removed)]
    #[case::sandbox(&["sandbox", "events"], Front::Removed)]
    #[case::decorators_list(&["decorators"], Front::Removed)]
    #[case::decorators_ls(&["decorators", "ls"], Front::Removed)]
    #[case::decorators_refresh(&["decorators", "refresh"], Front::Run)]
    #[case::decorators_run(&["decorators", "run", "x"], Front::Run)]
    #[case::watch_rm(&["watch", "rm", "a/b#1"], Front::Removed)]
    #[case::watch_ls(&["watch", "ls"], Front::Run)]
    #[case::guard_apply(&["guard", "apply", "3"], Front::Removed)]
    #[case::guard_apply_from_the_window(&["guard", "apply-shown", "3"], Front::Run)]
    #[case::guard_show(&["guard", "show", "3"], Front::Run)]
    #[case::guard_hook(&["guard"], Front::Run)]
    #[case::propose_open(&["propose", "open"], Front::Removed)]
    #[case::propose_add(&["propose", "add"], Front::Run)]
    #[case::request_approve(&["request", "approve", "ab"], Front::Removed)]
    #[case::request_approve_from_the_window(&["request", "approve-shown", "ab"], Front::Run)]
    #[case::request_revoke(&["request", "revoke", "w1"], Front::Run)]
    #[case::request_create(&["request", "--why", "x"], Front::Run)]
    #[case::layout_fit(&["layout", "fit", "%1", "9"], Front::Pane)]
    #[case::explore_list(&["explore"], Front::Pane)]
    #[case::explore_sync(&["explore", "sync", "api"], Front::Removed)]
    #[case::explore_shell(&["explore", "shell", "api"], Front::Removed)]
    #[case::artifacts_ls(&["artifacts", "ls", "--all"], Front::Removed)]
    #[case::artifacts_view(&["artifacts", "view", "plan-1"], Front::Removed)]
    #[case::proposal_pane(&["propose-ui", "--ws", "w1"], Front::Pane)]
    #[case::proposal_decision(&["propose-ui", "decide", "3"], Front::Run)]
    #[case::requests_pane(&["requests"], Front::Pane)]
    #[case::request_list(&["request", "ls"], Front::Removed)]
    #[case::up(&["up"], Front::Run)]
    fn the_next_major_runs_no_pane_or_person_command(#[case] words: &[&str], #[case] want: Front) {
        assert_eq!(front(&args(words), true), want);
    }

    #[rstest]
    #[case::bare(&[], Front::Window)]
    #[case::pane(&["sidebar"], Front::Pane)]
    #[case::diff_print(&["diff"], Front::Run)]
    #[case::request_list(&["request", "ls"], Front::Run)]
    #[case::artifacts_list(&["artifacts", "ls"], Front::Run)]
    #[case::artifacts_view(&["artifacts", "view", "plan-1"], Front::Run)]
    #[case::explore_sync(&["explore", "sync", "api"], Front::Run)]
    #[case::explore_shell(&["explore", "shell", "api"], Front::Run)]
    fn stable_refuses_only_panes(#[case] words: &[&str], #[case] want: Front) {
        assert_eq!(front(&args(words), false), want);
    }

    const STATUS: &[Ported] = &[&["status"], &["item", "view"]];

    #[test]
    fn every_command_in_the_next_major_help_runs() {
        let help = ob_cli::help::text("", true);
        let refused: Vec<&str> = help
            .lines()
            .filter_map(|line| line.strip_prefix("  overbridge "))
            .filter(|line| {
                let words: Vec<OsString> = line
                    .split_whitespace()
                    .take_while(|word| {
                        word.starts_with(|ch: char| ch.is_ascii_lowercase() || ch == '-')
                    })
                    .map(|word| word.split('|').next().unwrap_or(word).into())
                    .collect();

                matches!(front(&words, true), Front::Pane | Front::Removed)
            })
            .collect();

        assert_eq!(refused, Vec::<&str>::new());
    }

    #[rstest]
    #[case::nothing_ported(&[], &["status"], Route::External)]
    #[case::ported(STATUS, &["status", "--all"], Route::Rust)]
    #[case::two_word_command(STATUS, &["item", "view", "5"], Route::Rust)]
    #[case::prefix_only(STATUS, &["item"], Route::External)]
    #[case::not_ported(STATUS, &["phase"], Route::External)]
    #[case::no_args(STATUS, &[], Route::External)]
    #[case::local_review_clear(WORK, &["local-review", "clear"], Route::Rust)]
    #[case::top_run(TOP, &["top", "run", "deploy", "--repo", "api"], Route::Rust)]
    #[case::top_menu(TOP, &["top", "menu"], Route::Rust)]
    #[case::not_a_top_command(TOP, &["top"], Route::External)]
    #[case::no_command(TOP, &[], Route::External)]
    fn routes(#[case] ported: &[Ported], #[case] words: &[&str], #[case] want: Route) {
        assert_eq!(route(ported, &args(words)), want);
    }

    #[test]
    fn the_read_only_commands_are_ported() {
        let status = args(&["status", "--json"]);
        let config = args(&["config", "set", "agent", "x"]);
        let other = args(&["phase"]);

        assert_eq!(
            [&status, &config, &other].map(|arg| route(PORTED, arg)),
            [Route::Rust, Route::Rust, Route::External]
        );
    }

    #[rstest]
    #[case(CLIENTS, &["check", "--", "true"], Route::Rust)]
    #[case(CLIENTS, &["shell", "app", "--", "true"], Route::Rust)]
    #[case(CLIENTS, &["checkout"], Route::External)]
    #[case(PORTED, &["check"], Route::External)]
    #[case(CLIENTS, &["prs", "refresh", "--force"], Route::Rust)]
    #[case(CLIENTS, &["reviews", "refresh"], Route::Rust)]
    #[case(CLIENTS, &["prs", "act", "1"], Route::External)]
    #[case(WORK, &["prs", "act", "merge"], Route::Rust)]
    #[case(WORK, &["prs", "triage", "--cached"], Route::Rust)]
    #[case(CLIENTS, &["prs"], Route::External)]
    #[case(CLIENTS, &["reviews"], Route::External)]
    #[case(SANDBOX, &["sandbox", "events"], Route::Rust)]
    fn check_is_a_client_not_a_text_command(
        #[case] table: &[Ported],
        #[case] words: &[&str],
        #[case] want: Route,
    ) {
        assert_eq!(route(table, &args(words)), want);
    }

    #[rstest]
    #[case(&["repo", "ls"], Route::Rust)]
    #[case(&["repo", "unlock"], Route::Rust)]
    #[case(&["repo"], Route::Rust)]
    #[case(&["init"], Route::Rust)]
    #[case(&["diff", "open", "a.rs", "--web"], Route::Rust)]
    #[case(&["diff", "panel", "close"], Route::Rust)]
    #[case(&["diff", "--toggle", "mode"], Route::Rust)]
    #[case(&["diff", "--stats"], Route::Rust)]
    fn the_repo_commands_are_served_by_ob_work(#[case] words: &[&str], #[case] want: Route) {
        assert_eq!(route(WORK, &args(words)), want);
    }

    #[rstest]
    #[case(&["send", "w3", "hi"], Route::Rust)]
    #[case(&["send"], Route::Rust)]
    #[case(&["tab", "w1", "--prompt", "hi"], Route::Rust)]
    #[case(&["thaw", "w1"], Route::Rust)]
    #[case(&["next"], Route::Rust)]
    #[case(&["nexts"], Route::External)]
    #[case(&["icebox", "w1"], Route::Rust)]
    #[case(&["block", "w1", "--on", "w2"], Route::Rust)]
    #[case(&["relaunch", "w1"], Route::Rust)]
    #[case(&["model", "w1", "opus"], Route::Rust)]
    #[case(&["add", "lib", "--ws", "w1"], Route::Rust)]
    #[case(&["new", "fresh", "-r", "app"], Route::Rust)]
    #[case(&["newer"], Route::External)]
    #[case(&["checkout", "app", "feat/x"], Route::Rust)]
    #[case(&["start", "app", "5"], Route::Rust)]
    #[case(&["start", "app", "--task", "spike", "--prompt", "x"], Route::Rust)]
    #[case(&["checkouts"], Route::External)]
    #[case(&["pr"], Route::Rust)]
    #[case(&["pr", "app", "--ws", "w1"], Route::Rust)]
    #[case(&["tabs"], Route::External)]
    #[case(&["release"], Route::Rust)]
    #[case(&["rm", "w1"], Route::Rust)]
    #[case(&["rm", "w1", "--force"], Route::Rust)]
    #[case(&["rm"], Route::Rust)]
    #[case(&["rms"], Route::External)]
    #[case(&["cleanup", "mark"], Route::Rust)]
    #[case(&["cleanup"], Route::Rust)]
    #[case(&["cleanup", "--json", "--no-fetch"], Route::Rust)]
    #[case(&["sender"], Route::External)]
    #[case(&["gui"], Route::Rust)]
    #[case(&["gui", "--help"], Route::Rust)]
    #[case(&["guis"], Route::External)]
    #[case(&["up"], Route::Rust)]
    #[case(&["up", "--fresh"], Route::Rust)]
    #[case(&["up", "w1"], Route::Rust)]
    #[case(&["upgrade"], Route::External)]
    #[case(&["admin", "start"], Route::Rust)]
    #[case(&["admin", "start", "home", "-r", "app"], Route::Rust)]
    #[case(&["administer"], Route::External)]
    #[case(&["diff", "patch", "w1", "app", "stage", "--patch", "x"], Route::Rust)]
    #[case(&["diff"], Route::External)]
    fn the_lifecycle_commands_are_served_by_ob_life(#[case] words: &[&str], #[case] want: Route) {
        assert_eq!(route(LIFE, &args(words)), want);
    }

    #[rstest]
    #[case(&["request"], Route::Rust)]
    #[case(&["request", "ls", "--all"], Route::Rust)]
    #[case(&["request", "status", "abcdef"], Route::Rust)]
    #[case(&["requests"], Route::External)]
    #[case(&["requested"], Route::External)]
    fn request_is_served_by_ob_request_cmd(#[case] words: &[&str], #[case] want: Route) {
        assert_eq!(route(REQUEST, &args(words)), want);
    }

    #[rstest]
    #[case(&["mods"], Route::Rust)]
    #[case(&["mods", "install", "x"], Route::Rust)]
    #[case(&["upgrade", "1.2.3"], Route::Rust)]
    #[case(&["upgraded"], Route::External)]
    fn mods_and_upgrade_are_served_by_ob_mods(#[case] words: &[&str], #[case] want: Route) {
        assert_eq!(route(MODS, &args(words)), want);
    }

    #[rstest]
    #[case(&["migrate"], Route::Rust)]
    #[case(&["migrate", "--dry-run"], Route::Rust)]
    #[case(&["migrated"], Route::External)]
    fn migrate_is_served_by_ob_migrate(#[case] words: &[&str], #[case] want: Route) {
        assert_eq!(route(MIGRATE, &args(words)), want);
    }

    #[rstest]
    #[case(&[], true)]
    #[case(&["status"], true)]
    #[case(&["serve"], true)]
    #[case(&["hook", "PreToolUse"], false)]
    #[case(&["guard", "--record"], false)]
    #[case(&["migrate", "--dry-run"], false)]
    #[case(&["upgrade"], false)]
    fn an_ordinary_command_migrates_first(#[case] words: &[&str], #[case] want: bool) {
        assert_eq!(migrates_first(&args(words)), want);
    }

    #[rstest]
    #[case(&["guard", "ls"], Route::Rust)]
    #[case(&["guard", "show", "abc"], Route::Rust)]
    #[case(&["guard", "apply", "abc"], Route::Rust)]
    #[case(&["guard", "reject", "abc"], Route::Rust)]
    #[case(&["guard", "propose", "--why", "x"], Route::Rust)]
    #[case(&["guard"], Route::External)]
    fn the_guard_words_are_served_by_ob_guardprop(#[case] words: &[&str], #[case] want: Route) {
        assert_eq!(route(GUARD, &args(words)), want);
    }

    #[rstest]
    #[case(&["mcp"], true)]
    #[case(&["mcp", "--x"], false)]
    #[case(&["status"], false)]
    #[case(&[], false)]
    fn mcp_is_the_bare_word(#[case] words: &[&str], #[case] want: bool) {
        assert_eq!(is_mcp(&args(words)), want);
    }
}
