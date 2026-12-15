//! The dispatcher behind the `ob` binary: per command, run it in Rust or hand it to the TypeScript CLI.
//!
//! The decision is a pure function over the config modes, the kill switch and a registry of
//! ported commands, so porting a command only adds a registry row.

use std::ffi::OsString;

/// The environment variable that forces TypeScript whatever the config says.
pub const KILL_SWITCH: &str = "OVERBRIDGE_NO_RUST";

/// The environment variable naming the TypeScript CLI to run.
pub const TS_CLI_VAR: &str = "OVERBRIDGE_TS";

/// The TypeScript CLI when `OVERBRIDGE_TS` is unset: `overbridge` on `PATH`.
pub const DEFAULT_TS_CLI: &str = "overbridge";

/// How a surface answers, from the root config's `rust` block.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Mode {
    /// TypeScript only.
    #[default]
    Off,
    /// Both run; Rust's answer is compared with TypeScript's and dropped.
    Shadow,
    /// Rust answers.
    On,
}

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
    ported
        .iter()
        .any(|words| args.len() >= words.len() && words.iter().zip(args).all(|(w, a)| a == w))
}

/// Pick the implementation for `args`. The kill switch wins, then a command that is not ported,
/// then the `cli` mode: only `on` sends it to Rust (`shadow` runs both and is the caller's concern).
pub fn route(ported: &[Ported], cli: Mode, kill: bool, args: &[OsString]) -> Route {
    if kill || cli != Mode::On || !is_ported(ported, args) {
        Route::TypeScript
    } else {
        Route::Rust
    }
}

impl Mode {
    /// The mode named `text` in the config: `off`, `shadow` or `on`.
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "off" => Some(Self::Off),
            "shadow" => Some(Self::Shadow),
            "on" => Some(Self::On),
            _ => None,
        }
    }
}

/// The `rust.cli` mode of the root config at `root`: `on` when the file is missing or says nothing (the default), `off` when it is invalid.
pub fn cli_mode(root: &std::path::Path) -> Mode {
    ob_config::load_root_layers(&root.join("config.yml"))
        .ok()
        .and_then(|l| {
            l.to_json()
                .get("rust")?
                .get("cli")?
                .as_str()
                .and_then(Mode::parse)
        })
        .unwrap_or_default()
}

/// The program to run for the TypeScript CLI, from `OVERBRIDGE_TS` (an empty value counts as unset).
pub fn ts_cli(var: Option<OsString>) -> OsString {
    var.filter(|v| !v.is_empty())
        .unwrap_or_else(|| OsString::from(DEFAULT_TS_CLI))
}

/// Whether `args` is exactly `mcp`: the stdio tool server, which `ob` serves itself.
pub fn is_mcp(args: &[OsString]) -> bool {
    matches!(args, [word] if word == "mcp")
}

/// Whether the kill switch is set: any non-empty value but `0`.
pub fn kill_switch(var: Option<&OsString>) -> bool {
    var.is_some_and(|v| !v.is_empty() && v != "0")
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
    #[case::nothing_ported(&[], Mode::On, false, &["status"], Route::TypeScript)]
    #[case::ported_and_on(STATUS, Mode::On, false, &["status", "--all"], Route::Rust)]
    #[case::two_word_command(STATUS, Mode::On, false, &["item", "view", "5"], Route::Rust)]
    #[case::prefix_only(STATUS, Mode::On, false, &["item"], Route::TypeScript)]
    #[case::not_ported(STATUS, Mode::On, false, &["phase"], Route::TypeScript)]
    #[case::off(STATUS, Mode::Off, false, &["status"], Route::TypeScript)]
    #[case::shadow_answers_from_ts(STATUS, Mode::Shadow, false, &["status"], Route::TypeScript)]
    #[case::kill_switch_wins(STATUS, Mode::On, true, &["status"], Route::TypeScript)]
    #[case::no_args(STATUS, Mode::On, false, &[], Route::TypeScript)]
    fn routes(
        #[case] ported: &[Ported],
        #[case] cli: Mode,
        #[case] kill: bool,
        #[case] words: &[&str],
        #[case] want: Route,
    ) {
        assert_eq!(route(ported, cli, kill, &args(words)), want);
    }

    #[test]
    fn the_read_only_commands_are_ported() {
        let status = args(&["status", "--json"]);
        let config = args(&["config", "get", "agent"]);
        let repo = args(&["repo", "ls"]);
        let other = args(&["config", "set", "a", "b"]);

        assert_eq!(
            [&status, &config, &repo, &other].map(|a| route(PORTED, Mode::On, false, a)),
            [Route::Rust, Route::Rust, Route::Rust, Route::TypeScript]
        );
    }

    #[test]
    fn the_cli_mode_comes_from_the_root_config() {
        let dir = tempfile::tempdir().unwrap();
        let mode = |text: Option<&str>| {
            if let Some(t) = text {
                std::fs::write(dir.path().join("config.yml"), t).unwrap();
            }
            cli_mode(dir.path())
        };

        assert_eq!(mode(None), Mode::On);
        assert_eq!(mode(Some("version: 1\n")), Mode::On);
        assert_eq!(mode(Some("version: 1\nrust:\n  cli: off\n")), Mode::Off);
        assert_eq!(mode(Some("version: 1\nrust:\n  cli: on\n")), Mode::On);
        assert_eq!(
            mode(Some("version: 1\nrust:\n  cli: shadow\n")),
            Mode::Shadow
        );
        assert_eq!(mode(Some("rust: [broken")), Mode::Off);
    }

    #[rstest]
    #[case(&["mcp"], true)]
    #[case(&["mcp", "--x"], false)]
    #[case(&["status"], false)]
    #[case(&[], false)]
    fn mcp_is_the_bare_word(#[case] words: &[&str], #[case] want: bool) {
        assert_eq!(is_mcp(&args(words)), want);
    }

    #[rstest]
    #[case(None, false)]
    #[case(Some(""), false)]
    #[case(Some("0"), false)]
    #[case(Some("1"), true)]
    #[case(Some("yes"), true)]
    fn kill_switch_values(#[case] var: Option<&str>, #[case] want: bool) {
        let var = var.map(OsString::from);
        assert_eq!(kill_switch(var.as_ref()), want);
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
