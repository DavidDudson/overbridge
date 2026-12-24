//! Commands answered inside this process instead of by a child CLI.
//!
//! A call is taken only when every word of its argv is understood and the answer is a success; anything else, errors
//! included, is left to the wrapped executor so the text stays the CLI's own.

use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

use ob_cli::{Env, GitCli, Outcome};
use ob_config::Approvals;

use crate::js;
use crate::server::{Exec, Ran};

/// The environment variable listing the commands served in process, comma separated; empty serves none.
pub const NATIVE_VAR: &str = "OVERBRIDGE_MCP_NATIVE";

/// The commands served in process when `OVERBRIDGE_MCP_NATIVE` is unset.
pub const DEFAULT_NATIVE: &str = "history,status,config,repo";

/// The commands the variable names (or the default when unset).
#[must_use]
pub fn enabled(var: Option<&str>) -> Vec<String> {
    var.unwrap_or(DEFAULT_NATIVE)
        .split(',')
        .map(|string| String::from(js::trim(string)))
        .filter(|string| !string.is_empty())
        .collect()
}

/// Serves the ported commands from this process and hands the rest to the fallback.
#[derive(Debug)]
pub struct InProcess {
    meta: Option<PathBuf>,
    commands: Vec<String>,
    fallback: Box<dyn Exec>,
    env: Option<Env>,
}

impl InProcess {
    #[must_use]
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
            Outcome::Logged { stdout, stderr } => Some(Ran {
                code: 0,
                stdout,
                stderr,
            }),
            Outcome::Failed(message) => Some(Ran {
                code: 1,
                stdout: String::new(),
                stderr: format!("overbridge: {message}\n"),
            }),
            Outcome::Fallback => None,
        }
    }

    /// `comment-recommend`, library code with no CLI form: always answered here, never by the child. Whether comments need approval comes
    /// from the marker the scaffold writes for the workspace, as the agent hook reads it.
    fn recommend(&self, argv: &[String]) -> Ran {
        let Some(env) = self.env.as_ref() else {
            return Ran {
                code: 1,
                stdout: String::new(),
                stderr: "overbridge: cannot find the overbridge root\n".to_owned(),
            };
        };
        let gated = env.name.as_ref().is_some_and(|name| {
            Approvals::read_marker(&env.meta(), name)
                .unwrap_or_default()
                .needs("comments")
        });
        let reply = ob_recommend::run(argv.get(1..).unwrap_or_default(), gated, &env.cwd);

        Ran {
            code: reply.code,
            stdout: reply.stdout,
            stderr: reply.stderr,
        }
    }

    /// `local-review`, library code with no CLI form: always answered here, never by the child.
    fn local_review(&self, argv: &[String]) -> Ran {
        let Some(env) = self.env.as_ref() else {
            return Ran {
                code: 1,
                stdout: String::new(),
                stderr: "overbridge: cannot find the overbridge root\n".to_owned(),
            };
        };
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| u64::try_from(since.as_millis()).unwrap_or(0));
        let meta = env.meta();
        let reply = ob_localreview::run(
            argv,
            &ob_localreview::Env {
                root: &env.root,
                meta: &meta,
                name: env.name.as_deref(),
                now_ms,
            },
        );

        Ran {
            code: reply.code,
            stdout: reply.stdout,
            stderr: reply.stderr,
        }
    }

    /// `findings taxonomy|dispose|add|link|ls|stats|ingest`, library code with no CLI form: answered here, never by the child. `ingest`
    /// asks the child only for the PR's context (`pr context --full --json`). Any other word is none.
    fn findings(&self, argv: &[String]) -> Option<Ran> {
        let env = self.env.as_ref()?;
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| u64::try_from(since.as_millis()).unwrap_or(0));
        let meta = env.meta();
        let findings_env = ob_findings::Env {
            meta: &meta,
            name: env.name.as_deref(),
            now_ms,
        };

        if let Some(asked) = ob_findings::ingest_request(argv, &findings_env) {
            let reply = match asked {
                Err(reply) => reply,
                Ok(words) => {
                    let read = self.fallback.run(&words);

                    ob_findings::ingest_record(
                        &ob_findings::Context {
                            code: read.code,
                            stdout: &read.stdout,
                            stderr: &read.stderr,
                        },
                        &findings_env,
                    )
                }
            };

            return Some(Ran {
                code: reply.code,
                stdout: reply.stdout,
                stderr: reply.stderr,
            });
        }
        let reply = ob_findings::run(argv, &findings_env)?;

        Some(Ran {
            code: reply.code,
            stdout: reply.stdout,
            stderr: reply.stderr,
        })
    }

    /// `guard ls|show|propose|draft`: answered here, never by the child, which has no such word. Other words are none.
    fn guard(&self, argv: &[String]) -> Option<Ran> {
        if !matches!(
            argv.get(1).map(String::as_str),
            Some("ls" | "show" | "propose" | "draft")
        ) {
            return None;
        }
        let Some(env) = self.env.as_ref() else {
            return Some(Ran {
                code: 1,
                stdout: String::new(),
                stderr: "overbridge: cannot find the overbridge root\n".to_owned(),
            });
        };
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| i64::try_from(since.as_millis()).unwrap_or(0));
        let meta = env.meta();
        let config_file = env.root.join("config.yml");
        let tab = std::env::var("OVERBRIDGE_TAB").ok();
        let who = ob_guardprop::caller(
            &env.root,
            &meta,
            &env.cwd,
            env.name.as_deref(),
            tab.as_deref(),
        );
        let reply = ob_guardprop::run(
            argv.get(1..).unwrap_or_default(),
            &ob_guardprop::Env {
                meta: &meta,
                config_file: &config_file,
                now_ms,
                ws: who.ws.as_deref(),
                admin: who.admin,
                // a tool call is an agent's, whatever process tree the server runs in
                under_agent: true,
                interactive: false,
                confirm: |_question| false,
                new_id: ob_guardprop::random_id,
            },
        )?;

        Some(Ran {
            code: reply.code,
            stdout: reply.stdout,
            stderr: reply.stderr,
        })
    }

    fn on(&self, command: &str) -> bool {
        self.commands.iter().any(|ch| ch == command)
    }

    fn served(
        &self,
        argv: &[String],
        serve: fn(&[String], &std::path::Path) -> ob_history_native::Served,
    ) -> Ran {
        let Some(meta) = self.meta.as_deref() else {
            return Ran {
                code: 1,
                stdout: String::new(),
                stderr: "overbridge: cannot find the overbridge root\n".to_owned(),
            };
        };
        let served = serve(argv, meta);

        Ran {
            code: served.code,
            stdout: served.out,
            stderr: served.err,
        }
    }

    /// The reply to a command this process serves; none hands it to the fallback.
    fn here(&self, argv: &[String]) -> Option<Ran> {
        match argv.first().map(String::as_str) {
            Some("history") if self.on("history") => {
                Some(self.served(argv, ob_history_native::serve_cli))
            }
            Some("status") if self.on("status") => self.cli(argv),
            Some("config") if self.on("config") => self.cli(argv),
            Some("repo") if self.on("repo") => self.cli(argv),
            Some("comment-recommend") => Some(self.recommend(argv)),
            Some("local-review") => Some(self.local_review(argv)),
            Some("findings") => self.findings(argv),
            Some("guard") => self.guard(argv),
            _ => None,
        }
    }
}

impl Exec for InProcess {
    fn run(&self, argv: &[String]) -> Ran {
        self.here(argv).unwrap_or_else(|| self.fallback.run(argv))
    }

    fn run_until(&self, argv: &[String], stop: &AtomicBool) -> Ran {
        self.here(argv)
            .unwrap_or_else(|| self.fallback.run_until(argv, stop))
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

    fn native(commands: &str) -> InProcess {
        let meta = PathBuf::from(format!(
            "{}/../ob-history/tests/golden/meta",
            env!("CARGO_MANIFEST_DIR")
        ));

        InProcess::new(Some(meta), enabled(Some(commands)), Box::new(Child))
    }

    #[rstest]
    #[case(None, vec!["history", "status", "config", "repo"])]
    #[case(Some(""), vec![])]
    #[case(Some("history, pr"), vec!["history", "pr"])]
    fn the_enabled_list(#[case] var: Option<&str>, #[case] want: Vec<&str>) {
        assert_eq!(enabled(var), want);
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

    #[rstest]
    #[case("history --by hooks --ws typo", "no history for typo")]
    #[case("history --ws nosuch", "no history for nosuch")]
    fn a_history_error_is_the_errors_line_and_exit_1(#[case] argv: &str, #[case] message: &str) {
        assert_eq!(
            native("history").run(&words(argv)),
            Ran {
                code: 1,
                stdout: String::new(),
                stderr: format!("overbridge: {message}\n")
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
            |key| (key == "OVERBRIDGE_ROOT").then(|| root.clone()),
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
    fn what_ob_cli_cannot_judge_is_the_childs(#[case] listed: &str, #[case] argv: &str) {
        let (_dir, env) = root_with("");
        let ran = native(listed).with_env(env).run(&words(argv));

        assert_eq!(ran.code, 9);
        assert_eq!(ran.stdout, argv);
    }

    #[test]
    fn a_ported_command_with_an_unknown_flag_is_refused_here_and_starts_no_child() {
        let (_dir, env) = root_with("");
        let ran = native("status").with_env(env).run(&words("status --bogus"));

        assert_eq!(ran.code, 1);
        assert_eq!(ran.stdout, "");
        assert!(ran.stderr.starts_with("overbridge: "), "{}", ran.stderr);
    }

    #[test]
    fn guard_ls_is_answered_here_and_a_word_it_does_not_serve_is_the_childs() {
        let (dir, env) = root_with("");

        std::fs::create_dir_all(dir.path().join(".overbridge/proposals")).unwrap();
        let native = native("").with_env(env);

        assert_eq!(
            native.run(&words("guard ls")),
            Ran {
                code: 0,
                stdout: "no open proposals\n".to_owned(),
                stderr: String::new()
            }
        );
        assert_eq!(native.run(&words("guard apply abc")).code, 9);
    }

    #[test]
    fn guard_ls_without_a_root_says_so_and_starts_no_child() {
        assert_eq!(
            native("").with_env(None).run(&words("guard ls")),
            Ran {
                code: 1,
                stdout: String::new(),
                stderr: "overbridge: cannot find the overbridge root\n".to_owned()
            }
        );
    }

    #[test]
    fn a_ported_command_not_listed_is_the_childs() {
        let (_dir, env) = root_with("");

        assert_eq!(
            native("history").with_env(env).run(&words("repo ls")).code,
            9
        );
    }

    #[test]
    fn comment_recommend_is_answered_here_and_never_by_the_child() {
        let (dir, env) = root_with("");
        let agent = dir.path().join(".overbridge/agent");

        std::fs::create_dir_all(&agent).unwrap();
        std::fs::create_dir_all(dir.path().join("w")).unwrap();
        std::fs::write(dir.path().join("w/p.json"), "[]").unwrap();

        let root = dir.path().to_str().unwrap().to_owned();
        let env = Env::from_vars(
            |key| match key {
                "OVERBRIDGE_ROOT" => Some(root.clone()),
                "OVERBRIDGE_NAME" => Some("w".to_owned()),
                _ => None,
            },
            dir.path().join("w"),
        )
        .or(env);
        let exec = native("").with_env(env);
        let argv = words("comment-recommend table p.json");

        std::fs::write(agent.join("w.approvals"), "").unwrap();

        assert_eq!(
            exec.run(&argv).stdout,
            "{\"ok\":false,\"error\":\"comments need no approval in this workspace (agent.approvals), so this step does not run\"}\n"
        );

        std::fs::write(agent.join("w.approvals"), "comments\n").unwrap();

        assert_eq!(
            exec.run(&argv),
            Ran {
                code: 0,
                stdout: "{\"ok\":true,\"rows\":[],\"dropped\":0,\"table\":\"| # | file:line | comment | why |\\n| - | --------- | ------- | --- |\"}\n".to_owned(),
                stderr: String::new()
            }
        );
    }

    #[test]
    fn local_review_is_answered_here_and_never_by_the_child() {
        let (dir, _env) = root_with("");

        std::fs::create_dir_all(dir.path().join("w")).unwrap();
        std::fs::create_dir_all(dir.path().join(".overbridge")).unwrap();
        std::fs::write(
            dir.path().join(".overbridge/state.json"),
            r#"{"version":1,"workspaces":{"w":{"created":"2026-12-01T00:00:00.000Z","repos":{}}}}"#,
        )
        .unwrap();

        let root = dir.path().to_str().unwrap().to_owned();
        let env = Env::from_vars(
            |key| match key {
                "OVERBRIDGE_ROOT" => Some(root.clone()),
                "OVERBRIDGE_NAME" => Some("w".to_owned()),
                _ => None,
            },
            dir.path().join("w"),
        );
        let exec = native("").with_env(env);

        assert_eq!(
            exec.run(&words("local-review clear")),
            Ran {
                code: 0,
                stdout: String::new(),
                stderr: "w is no longer awaiting local review\n".to_owned()
            }
        );
    }

    #[test]
    fn findings_are_answered_here_and_ingest_asks_the_child_for_the_context() {
        let (dir, _env) = root_with("");

        std::fs::create_dir_all(dir.path().join(".overbridge")).unwrap();

        let root = dir.path().to_str().unwrap().to_owned();
        let env = Env::from_vars(
            |key| match key {
                "OVERBRIDGE_ROOT" => Some(root.clone()),
                "OVERBRIDGE_NAME" => Some("w".to_owned()),
                _ => None,
            },
            dir.path().join("w"),
        );
        let exec = native("").with_env(env);
        let say = |text: &[&str]| -> Ran {
            exec.run(
                &text
                    .iter()
                    .map(|word| (*word).to_owned())
                    .collect::<Vec<_>>(),
            )
        };

        assert_eq!(
            say(&[
                "findings",
                "add",
                "--items",
                r#"{"source":"copilot","recommendation":"Use a Set here.","id":"f1"}"#
            ]),
            Ran {
                code: 0,
                stdout: "{\"recorded\":1,\"ids\":[\"f1\"]}\n".to_owned(),
                stderr: String::new()
            }
        );
        assert_eq!(
            say(&[
                "findings",
                "dispose",
                "--items",
                r#"{"id":"f1","outcome":"actioned","note":"applied the fix"}"#
            ]),
            Ran {
                code: 0,
                stdout: "recorded 1 disposition(s): 1 actioned, 0 not actioned\n".to_owned(),
                stderr: String::new()
            }
        );
        assert_eq!(
            say(&["findings", "link", "--key", "k", "f1", "f1"]).stdout,
            "linked 2 findings as one issue\n"
        );
        let listed = say(&["findings", "ls"]);

        assert_eq!(listed.code, 0);
        assert!(
            listed.stdout.starts_with("f1  copilot/"),
            "{}",
            listed.stdout
        );
        // the child answers `pr context --full --json`; the findings of its bot threads are stored here
        assert_eq!(
            say(&["findings", "ingest"]),
            Ran {
                code: 1,
                stdout: String::new(),
                stderr: "overbridge: no PR context: pr context exited 9\n".to_owned()
            }
        );
    }

    #[derive(Debug)]
    struct Context(&'static str);

    impl Exec for Context {
        fn run(&self, argv: &[String]) -> Ran {
            assert_eq!(argv, words("pr context --full --json"));

            Ran {
                code: 0,
                stdout: self.0.to_owned(),
                stderr: String::new(),
            }
        }
    }

    #[test]
    fn ingest_stores_the_bot_threads_of_the_context_the_child_printed() {
        let (dir, _env) = root_with("");

        std::fs::create_dir_all(dir.path().join(".overbridge")).unwrap();

        let root = dir.path().to_str().unwrap().to_owned();
        let env = Env::from_vars(
            |key| match key {
                "OVERBRIDGE_ROOT" => Some(root.clone()),
                "OVERBRIDGE_NAME" => Some("w".to_owned()),
                _ => None,
            },
            dir.path().join("w"),
        );
        let context = r#"{"pr":"o/r#7","threads":[{"id":"T1","path":"a.ts","line":4,"bot":true,"comments":[{"author":"copilot-pull-request-reviewer[bot]","bot":true,"body":"Use a Set here."}]},{"id":"T2","path":"b.ts","line":1,"bot":false,"comments":[{"author":"alice","bot":false,"body":"ok"}]}]}"#;
        let exec = InProcess::new(
            Some(PathBuf::new()),
            enabled(Some("")),
            Box::new(Context(context)),
        )
        .with_env(env);
        let ran = exec.run(&words("findings ingest"));

        assert_eq!(ran.code, 0, "{}", ran.stderr);
        assert!(
            ran.stdout
                .starts_with("{\"recorded\":1,\"pr\":7,\"findings\":[{\"id\":\"b-"),
            "{}",
            ran.stdout
        );
        assert!(exec.run(&words("findings ls")).stdout.contains("copilot/"));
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
        let exec = InProcess::new(
            Some(meta),
            enabled(Some("history")),
            Box::new(Counting(std::sync::Arc::clone(&calls))),
        );

        assert_eq!(exec.run(&words("history --by hooks --json")).code, 0);
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 0);
        assert_eq!(exec.run(&words("history --ws nosuch")).code, 1);
        assert_eq!(exec.run(&words("logs ls")).code, 9);
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
    }
}
