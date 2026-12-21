//! The dispatcher behind the `ob` binary: per command, run it in Rust or hand it to the TypeScript CLI.
//!
//! The decision is a pure function over a registry of ported commands, so porting a command only adds a registry row.

pub mod sections;

use std::ffi::OsString;

/// The environment variable naming the TypeScript CLI to run.
pub const TS_CLI_VAR: &str = "OVERBRIDGE_TS";

/// The TypeScript CLI when `OVERBRIDGE_TS` is unset: `overbridge` on `PATH`.
pub const DEFAULT_TS_CLI: &str = "overbridge";

/// Who runs a command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Route {
    TypeScript,
    Rust,
}

/// A command the Rust port has taken over: its leading words, such as `["status"]`.
pub type Ported = &'static [&'static str];

/// The commands the Rust port has taken over: the read-only ones `ob-cli` serves.
pub const PORTED: &[Ported] = ob_cli::PORTED;

/// Whether `args` starts with the words of a ported command.
fn is_ported(ported: &[Ported], args: &[OsString]) -> bool {
    ported.iter().any(|words| {
        // the empty row is a bare `ob`, not a prefix of every command
        (words.is_empty() == args.is_empty())
            && args.len() >= words.len()
            && words.iter().zip(args).all(|(ws, arg)| arg == ws)
    })
}

/// Pick the implementation for `args`: Rust when it starts with the words of a ported command, else TypeScript.
#[must_use]
pub fn route(ported: &[Ported], args: &[OsString]) -> Route {
    if is_ported(ported, args) {
        Route::Rust
    } else {
        Route::TypeScript
    }
}

/// The commands Rust runs itself, with the process's stdout, stderr and exit code, not as text in and text out: `ob check`.
pub const CLIENTS: &[Ported] = &[
    &["check"],
    &["shell"],
    &["worklist", "refresh"],
    &["top", "refresh"],
    &["explore", "shell"],
    &["prs", "refresh"],
    &["reviews", "refresh"],
];

/// The commands `ob-work` runs with the process's stdout, stderr and exit code: `whoami`, `phase`, `ahead`.
pub const WORK: &[Ported] = ob_work::ROUTES;

/// The commands `ob-life` runs with the process's stderr and exit code: the workspace lifecycle, `release`, `cleanup mark`.
pub const LIFE: &[Ported] = ob_life::ROUTES;

/// The commands `ob-request-cmd` runs with the process's stdout, stderr and exit code: `request`.
pub const REQUEST: &[Ported] = ob_request_cmd::ROUTES;

/// The commands `ob-explore` runs with the process's terminal and exit code: the bare `explore` list.
pub const EXPLORE: &[Ported] = ob_explore::ROUTES;

/// The commands `ob-perf-cmd` runs with the process's terminal and exit code: `perf`.
pub const PERF: &[Ported] = ob_perf_cmd::ROUTES;

/// The commands `ob-sidebar-run` runs with the process's terminal and exit code: `sidebar`.
pub const SIDEBAR: &[Ported] = ob_sidebar_run::ROUTES;

/// The commands `ob-worklist-run` runs with the process's terminal and exit code: the bare `worklist` pane.
pub const WORKLIST: &[Ported] = ob_worklist_run::ROUTES;

/// The commands `ob-prs-run` runs with the process's terminal and exit code: the bare `prs` and `reviews` panes.
pub const PRS: &[Ported] = ob_prs_run::ROUTES;

/// The commands `ob-top-run` runs with the process's terminal and exit code: the `top` pane, `top run` and `explore panel`.
pub const TOP: &[Ported] = ob_top_run::ROUTES;

/// The commands `ob-guardprop` runs with the process's stdout, stderr and exit code: `guard ls` and `guard show`.
pub const GUARD: &[Ported] = ob_guardprop::ROUTES;

/// The commands `ob-propose` runs with the process's stdout, stderr and exit code: `propose add`, `update`, `status`, `clear`.
pub const PROPOSE: &[Ported] = ob_propose::ROUTES;

/// The commands `ob-propose-ui` runs: the review pane, `propose-ui`.
pub const PROPOSE_UI: &[Ported] = ob_propose_ui::ROUTES;

/// The commands `ob-mods` runs with the process's stdout, stderr and exit code: `mods` and `upgrade`.
pub const MODS: &[Ported] = ob_mods::ROUTES;

/// The commands `obd-cmd` runs with the process's stdout, stderr and exit code: the ones the daemon owns, `priority`.
pub const DAEMON: &[Ported] = obd_cmd::ROUTES;

/// The commands `ob-sandbox` answers from the sandbox event files: `sandbox summary|events|suggest`.
pub const SANDBOX: &[Ported] = &[&["sandbox"]];

/// The commands `obd-client` runs with the process's stdout, stderr and exit code: `server` and `serve`.
pub const SERVER: &[Ported] = obd_client::SERVER_ROUTES;

/// The program to run for the TypeScript CLI, from `OVERBRIDGE_TS` (an empty value counts as unset).
#[must_use]
pub fn ts_cli(var: Option<OsString>) -> OsString {
    var.filter(|value| !value.is_empty())
        .unwrap_or_else(|| OsString::from(DEFAULT_TS_CLI))
}

/// Whether `args` is exactly `mcp`: the stdio tool server, which `ob` serves itself.
#[must_use]
pub fn is_mcp(args: &[OsString]) -> bool {
    matches!(args, [word] if word == "mcp")
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    fn args(words: &[&str]) -> Vec<OsString> {
        words.iter().map(OsString::from).collect()
    }

    const STATUS: &[Ported] = &[&["status"], &["item", "view"]];

    #[rstest]
    #[case::nothing_ported(&[], &["status"], Route::TypeScript)]
    #[case::ported(STATUS, &["status", "--all"], Route::Rust)]
    #[case::two_word_command(STATUS, &["item", "view", "5"], Route::Rust)]
    #[case::prefix_only(STATUS, &["item"], Route::TypeScript)]
    #[case::not_ported(STATUS, &["phase"], Route::TypeScript)]
    #[case::no_args(STATUS, &[], Route::TypeScript)]
    #[case::worklist_pane(WORKLIST, &["worklist"], Route::Rust)]
    #[case::local_review_pane(WORK, &["local-review-pane"], Route::Rust)]
    #[case::prs_pane(PRS, &["prs"], Route::Rust)]
    #[case::reviews_pane(PRS, &["reviews"], Route::Rust)]
    #[case::top_pane(TOP, &["top"], Route::Rust)]
    #[case::top_pane_of_a_workspace(TOP, &["top", "--ws", "w1"], Route::Rust)]
    #[case::top_run(TOP, &["top", "run", "deploy", "--repo", "api"], Route::Rust)]
    #[case::explore_panel(TOP, &["explore", "panel", "api"], Route::Rust)]
    #[case::bare_explore_is_not_the_panel(TOP, &["explore"], Route::TypeScript)]
    #[case::explore_shell_is_not_the_panel(TOP, &["explore", "shell", "api"], Route::TypeScript)]
    #[case::sync_is_not_the_panel(TOP, &["explore", "sync", "api"], Route::TypeScript)]
    #[case::no_command(TOP, &[], Route::TypeScript)]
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
            [Route::Rust, Route::Rust, Route::TypeScript]
        );
    }

    #[rstest]
    #[case(CLIENTS, &["check", "--", "true"], Route::Rust)]
    #[case(CLIENTS, &["shell", "app", "--", "true"], Route::Rust)]
    #[case(CLIENTS, &["checkout"], Route::TypeScript)]
    #[case(PORTED, &["check"], Route::TypeScript)]
    #[case(CLIENTS, &["prs", "refresh", "--force"], Route::Rust)]
    #[case(CLIENTS, &["reviews", "refresh"], Route::Rust)]
    #[case(CLIENTS, &["prs", "act", "1"], Route::TypeScript)]
    #[case(WORK, &["prs", "act", "merge"], Route::Rust)]
    #[case(WORK, &["prs", "triage", "--cached"], Route::Rust)]
    #[case(CLIENTS, &["prs"], Route::TypeScript)]
    #[case(CLIENTS, &["reviews"], Route::TypeScript)]
    #[case(SANDBOX, &["sandbox", "events"], Route::Rust)]
    #[case(PERF, &["perf"], Route::Rust)]
    #[case(PERF, &["sidebar"], Route::TypeScript)]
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
    #[case(&["diff", "pane"], Route::Rust)]
    #[case(&["turns"], Route::Rust)]
    #[case(&["turns", "--ws", "w"], Route::Rust)]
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
    #[case(&["keys"], Route::Rust)]
    #[case(&["keyss"], Route::TypeScript)]
    #[case(&["nexts"], Route::TypeScript)]
    #[case(&["icebox", "w1"], Route::Rust)]
    #[case(&["block", "w1", "--on", "w2"], Route::Rust)]
    #[case(&["relaunch", "w1"], Route::Rust)]
    #[case(&["model", "w1", "opus"], Route::Rust)]
    #[case(&["add", "lib", "--ws", "w1"], Route::Rust)]
    #[case(&["new", "fresh", "-r", "app"], Route::Rust)]
    #[case(&["newer"], Route::TypeScript)]
    #[case(&["checkout", "app", "feat/x"], Route::Rust)]
    #[case(&["start", "app", "5"], Route::Rust)]
    #[case(&["start", "app", "--task", "spike", "--prompt", "x"], Route::Rust)]
    #[case(&["checkouts"], Route::TypeScript)]
    #[case(&["pr"], Route::Rust)]
    #[case(&["pr", "app", "--ws", "w1"], Route::Rust)]
    #[case(&["tabs"], Route::TypeScript)]
    #[case(&["layout"], Route::Rust)]
    #[case(&["layouts"], Route::TypeScript)]
    #[case(&["release"], Route::Rust)]
    #[case(&["rm", "w1"], Route::Rust)]
    #[case(&["rm", "w1", "--force"], Route::Rust)]
    #[case(&["rm"], Route::Rust)]
    #[case(&["rms"], Route::TypeScript)]
    #[case(&["cleanup", "mark"], Route::Rust)]
    #[case(&["cleanup"], Route::Rust)]
    #[case(&["cleanup", "--json", "--no-fetch"], Route::Rust)]
    #[case(&["sender"], Route::TypeScript)]
    #[case(&["claude", "w1"], Route::Rust)]
    #[case(&["claude", "@root", "--", "--model", "opus"], Route::Rust)]
    #[case(&["claude"], Route::Rust)]
    #[case(&["claudes"], Route::TypeScript)]
    #[case(&["gui"], Route::Rust)]
    #[case(&["gui", "--help"], Route::Rust)]
    #[case(&["guis"], Route::TypeScript)]
    #[case(&["up"], Route::Rust)]
    #[case(&["up", "--fresh"], Route::Rust)]
    #[case(&["up", "w1"], Route::Rust)]
    #[case(&["upgrade"], Route::TypeScript)]
    #[case(&["admin", "start"], Route::Rust)]
    #[case(&["admin", "start", "home", "-r", "app"], Route::Rust)]
    #[case(&["administer"], Route::TypeScript)]
    #[case(&["diff", "patch", "w1", "app", "stage", "--patch", "x"], Route::Rust)]
    #[case(&["diff"], Route::TypeScript)]
    fn the_lifecycle_commands_are_served_by_ob_life(#[case] words: &[&str], #[case] want: Route) {
        assert_eq!(route(LIFE, &args(words)), want);
    }

    #[rstest]
    #[case(&["request"], Route::Rust)]
    #[case(&["request", "ls", "--all"], Route::Rust)]
    #[case(&["request", "status", "abcdef"], Route::Rust)]
    #[case(&["requests"], Route::Rust)]
    #[case(&["requested"], Route::TypeScript)]
    fn request_is_served_by_ob_request_cmd(#[case] words: &[&str], #[case] want: Route) {
        assert_eq!(route(REQUEST, &args(words)), want);
    }

    #[rstest]
    #[case(&["mods"], Route::Rust)]
    #[case(&["mods", "install", "x"], Route::Rust)]
    #[case(&["upgrade", "1.2.3"], Route::Rust)]
    #[case(&["upgraded"], Route::TypeScript)]
    fn mods_and_upgrade_are_served_by_ob_mods(#[case] words: &[&str], #[case] want: Route) {
        assert_eq!(route(MODS, &args(words)), want);
    }

    #[rstest]
    #[case(&["guard", "ls"], Route::Rust)]
    #[case(&["guard", "show", "abc"], Route::Rust)]
    #[case(&["guard", "apply", "abc"], Route::Rust)]
    #[case(&["guard", "reject", "abc"], Route::Rust)]
    #[case(&["guard", "propose", "--why", "x"], Route::Rust)]
    #[case(&["guard"], Route::TypeScript)]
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

    #[test]
    fn ts_cli_defaults_to_overbridge_on_path() {
        assert_eq!(ts_cli(None), OsString::from("overbridge"));
        assert_eq!(ts_cli(Some(OsString::new())), OsString::from("overbridge"));
        assert_eq!(
            ts_cli(Some("/x/overbridge".into())),
            OsString::from("/x/overbridge")
        );
    }
}
