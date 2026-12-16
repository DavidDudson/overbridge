//! Commands answered inside this process instead of by a child CLI.
//!
//! A call is taken only when every word of its argv is understood and the answer is a success; anything else, errors
//! included, is left to the wrapped executor so the text stays the CLI's own.

use std::path::PathBuf;

use ob_cli::{Env, GitCli, Outcome};

use crate::js;
use crate::server::{Exec, Ran};

/// The environment variable listing the commands served in process, comma separated; empty serves none.
pub const NATIVE_VAR: &str = "OVERBRIDGE_MCP_NATIVE";

/// The commands served in process when `OVERBRIDGE_MCP_NATIVE` is unset.
pub const DEFAULT_NATIVE: &str = "history,status,config,repo";

/// The commands the variable names (or the default when unset).
pub fn enabled(var: Option<&str>) -> Vec<String> {
    var.unwrap_or(DEFAULT_NATIVE)
        .split(',')
        .map(|s| String::from(js::trim(s)))
        .filter(|s| !s.is_empty())
        .collect()
}

/// A parsed `history --by hooks` call.
#[derive(Debug, PartialEq)]
struct Hooks {
    ws: Option<String>,
    hours: Option<f64>,
    json: bool,
}

/// The argv as a hooks view call, or none when it is anything else (another view, an unknown flag, a bad value).
fn parse_hooks(argv: &[String]) -> Option<Hooks> {
    let mut words = argv.iter().map(String::as_str);
    let mut call = Hooks {
        ws: None,
        hours: None,
        json: false,
    };
    let mut by = false;

    if words.next() != Some("history") {
        return None;
    }

    while let Some(word) = words.next() {
        match word {
            "--by" => by = words.next() == Some("hooks"),
            "--ws" => call.ws = Some(String::from(words.next()?)),
            "--hours" => {
                let hours = js::parse_number(words.next()?);

                if !(hours > 0.0 && hours.is_finite()) {
                    return None;
                }

                call.hours = Some(hours);
            }
            "--json" => call.json = true,
            _ => return None,
        }
    }

    by.then_some(call)
}

/// Serves the ported commands from this process and hands the rest to the fallback.
#[derive(Debug)]
pub struct NativeExec {
    meta: Option<PathBuf>,
    commands: Vec<String>,
    fallback: Box<dyn Exec>,
    env: Option<Env>,
}

impl NativeExec {
    pub fn new(meta: Option<PathBuf>, commands: Vec<String>, fallback: Box<dyn Exec>) -> Self {
        Self {
            meta,
            commands,
            fallback,
            env: Env::from_process(),
        }
    }

    /// The context the ported CLI commands (`status`, `config get`, `repo ls`) run in; none leaves them to the child.
    #[must_use]
    pub fn with_env(mut self, env: Option<Env>) -> Self {
        self.env = env;
        self
    }

    /// A ported CLI command (`status`, `config get`, `repo ls`) answered by `ob-cli`, the text the CLI prints; none when it cannot judge.
    fn cli(&self, argv: &[String]) -> Option<Ran> {
        match ob_cli::run(self.env.as_ref()?, &GitCli, argv) {
            Outcome::Done(stdout) => Some(Ran {
                code: 0,
                stdout,
                stderr: String::new(),
            }),
            Outcome::Fallback => None,
        }
    }

    fn on(&self, command: &str) -> bool {
        self.commands.iter().any(|c| c == command)
    }

    fn history(&self, argv: &[String]) -> Option<Ran> {
        let meta = self.meta.as_deref()?;
        let call = parse_hooks(argv)?;

        if let Some(ws) = call.ws.as_deref()
            && !ob_history::store::workspaces(&meta.join("history"))
                .iter()
                .any(|w| w == ws)
        {
            return None;
        }

        let since = call
            .hours
            .map_or(0.0, |h| (-h).mul_add(3_600_000.0, now_ms()));
        let text = ob_history::hooks::report(meta, call.ws.as_deref(), since, call.json).ok()?;

        Some(Ran {
            code: 0,
            stdout: format!("{text}\n"),
            stderr: String::new(),
        })
    }
}

#[allow(
    clippy::cast_precision_loss,
    reason = "epoch milliseconds fit a double exactly until the year 287396"
)]
fn now_ms() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |d| d.as_millis() as f64)
}

impl Exec for NativeExec {
    fn run(&self, argv: &[String]) -> Ran {
        let served = match argv.first().map(String::as_str) {
            Some("history") if self.on("history") => self.history(argv),
            Some("status" | "st") if self.on("status") => self.cli(argv),
            Some("config") if self.on("config") => self.cli(argv),
            Some("repo") if self.on("repo") => self.cli(argv),
            _ => None,
        };

        served.unwrap_or_else(|| self.fallback.run(argv))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    #[derive(Debug)]
    struct Child;

    impl Exec for Child {
        fn run(&self, argv: &[String]) -> Ran {
            Ran {
                code: 9,
                stdout: argv.join(" "),
                stderr: String::new(),
            }
        }
    }

    fn words(text: &str) -> Vec<String> {
        text.split(' ').map(String::from).collect()
    }

    fn golden(file: &str) -> String {
        std::fs::read_to_string(format!(
            "{}/../ob-history/tests/golden/{file}",
            env!("CARGO_MANIFEST_DIR")
        ))
        .unwrap()
    }

    fn native(commands: &str) -> NativeExec {
        let meta = PathBuf::from(format!(
            "{}/../ob-history/tests/golden/meta",
            env!("CARGO_MANIFEST_DIR")
        ));

        NativeExec::new(Some(meta), enabled(Some(commands)), Box::new(Child))
    }

    #[rstest]
    #[case(None, vec!["history", "status", "config", "repo"])]
    #[case(Some(""), vec![])]
    #[case(Some("history, pr"), vec!["history", "pr"])]
    fn the_enabled_list(#[case] var: Option<&str>, #[case] want: Vec<&str>) {
        assert_eq!(enabled(var), want);
    }

    #[rstest]
    #[case("history --by hooks --json", true)]
    #[case("history --by hooks --ws alpha --hours 2", true)]
    #[case("history --by calls", false)]
    #[case("history --json", false)]
    #[case("history --by hooks --tool bash", false)]
    #[case("history --by hooks --hours 0", false)]
    #[case("history --by hooks --hours abc", false)]
    #[case("history --by hooks --ws", false)]
    #[case("pr status --by hooks", false)]
    fn which_calls_are_understood(#[case] argv: &str, #[case] taken: bool) {
        assert_eq!(parse_hooks(&words(argv)).is_some(), taken);
    }

    #[rstest]
    #[case("history --by hooks", "hooks.txt")]
    #[case("history --by hooks --json", "hooks.json")]
    #[case("history --by hooks --ws alpha", "hooks-alpha.txt")]
    fn a_hooks_view_is_what_the_cli_prints(#[case] argv: &str, #[case] file: &str) {
        let ran = native("history").run(&words(argv));

        assert_eq!(
            ran,
            Ran {
                code: 0,
                stdout: golden(file),
                stderr: String::new()
            }
        );
    }

    #[rstest]
    #[case("history --by hooks --ws typo")]
    #[case("history --by cache")]
    #[case("logs ls")]
    fn anything_else_is_the_childs(#[case] argv: &str) {
        assert_eq!(
            native("history").run(&words(argv)),
            Ran {
                code: 9,
                stdout: String::from(argv),
                stderr: String::new()
            }
        );
    }

    #[test]
    fn a_command_not_listed_is_the_childs() {
        let argv = "history --by hooks";

        assert_eq!(native("").run(&words(argv)).code, 9);
    }

    fn root_with(repos: &str) -> (tempfile::TempDir, Option<Env>) {
        let dir = tempfile::tempdir().unwrap();

        std::fs::write(dir.path().join("repos.toml"), repos).unwrap();

        let root = dir.path().to_str().unwrap().to_owned();
        let env = Env::from_vars(
            |k| (k == "OVERBRIDGE_ROOT").then(|| root.clone()),
            dir.path().to_path_buf(),
        );

        (dir, env)
    }

    #[test]
    fn a_ported_cli_command_is_what_the_cli_prints_and_starts_no_child() {
        let (_dir, env) = root_with("[repos.alpha]\nurl = \"git@example.com:o/alpha.git\"\n");
        let ran = native("repo").with_env(env).run(&words("repo ls"));

        assert_eq!(
            (ran.code, ran.stderr, ran.stdout.lines().count()),
            (0, String::new(), 2)
        );
        assert!(ran.stdout.contains("alpha"), "{}", ran.stdout);
    }

    #[rstest]
    #[case("repo", "repo add x y")]
    #[case("repo", "config get")]
    #[case("config", "config set a b")]
    #[case("status", "status --bogus")]
    fn what_ob_cli_cannot_judge_is_the_childs(#[case] listed: &str, #[case] argv: &str) {
        let (_dir, env) = root_with("");
        let ran = native(listed).with_env(env).run(&words(argv));

        assert_eq!(ran.code, 9);
        assert_eq!(ran.stdout, argv);
    }

    #[test]
    fn a_ported_command_not_listed_is_the_childs() {
        let (_dir, env) = root_with("");

        assert_eq!(
            native("history").with_env(env).run(&words("repo ls")).code,
            9
        );
    }

    #[derive(Debug)]
    struct Counting(std::sync::Arc<std::sync::atomic::AtomicUsize>);

    impl Exec for Counting {
        fn run(&self, _argv: &[String]) -> Ran {
            self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);

            Ran {
                code: 9,
                stdout: String::new(),
                stderr: String::new(),
            }
        }
    }

    #[test]
    fn a_served_call_never_starts_a_child() {
        // the saving is the child process itself (tens of ms each): a served call must not reach the fallback
        let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));

        let meta = PathBuf::from(format!(
            "{}/../ob-history/tests/golden/meta",
            env!("CARGO_MANIFEST_DIR")
        ));
        let exec = NativeExec::new(
            Some(meta),
            enabled(Some("history")),
            Box::new(Counting(std::sync::Arc::clone(&calls))),
        );

        assert_eq!(exec.run(&words("history --by hooks --json")).code, 0);
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 0);
        assert_eq!(exec.run(&words("history --by cache")).code, 9);
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
    }
}
