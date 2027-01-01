//! A call is served in process only when every argv word is understood and it succeeds; otherwise the child runs, so
//! error text stays the CLI's.

use ob_shellview::Vocabulary;
use std::borrow::Cow;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

use ob_cli::{Env, GitCli, Outcome};
use ob_config::Approvals;

use crate::js;
use crate::server::{Exec, Ran};

/// Commands served in process, comma separated; empty serves none.
pub const NATIVE_VAR: &str = "OVERBRIDGE_MCP_NATIVE";

/// Used when `OVERBRIDGE_MCP_NATIVE` is unset.
pub const DEFAULT_NATIVE: &str = "history,status,config,repo";

#[must_use]
pub fn enabled(var: Option<&str>) -> Vec<String> {
    var.unwrap_or(DEFAULT_NATIVE)
        .split(',')
        .map(|string| String::from(js::trim(string)))
        .filter(|string| !string.is_empty())
        .collect()
}

#[derive(Debug)]
pub struct InProcess {
    meta: Option<PathBuf>,
    commands: Vec<String>,
    fallback: Box<dyn Exec>,
    env: Option<Env>,
    history: ServeHistory,
    next_major: bool,
    vocabulary: Vocabulary,
}

pub type ServeHistory = fn(&[String], &std::path::Path, Vocabulary) -> ob_history_native::Served;

#[must_use]
pub fn from_files(
    argv: &[String],
    meta: &std::path::Path,
    vocabulary: Vocabulary,
) -> ob_history_native::Served {
    ob_history_native::serve_cli(argv, meta, &|_| None, vocabulary)
}

impl InProcess {
    #[must_use]
    pub fn new(
        meta: Option<PathBuf>,
        commands: Vec<String>,
        fallback: Box<dyn Exec>,
        vocabulary: Vocabulary,
    ) -> Self {
        Self {
            meta,
            commands,
            fallback,
            env: Env::from_process(vocabulary),
            history: from_files,
            next_major: ob_proc::next_major(),
            vocabulary,
        }
    }

    #[must_use]
    pub const fn with_next_major(mut self, next_major: bool) -> Self {
        self.next_major = next_major;
        self
    }

    /// Behind `next_major`, a `history` call that picks no rows of its own asks for the caller's
    /// workspace: every workspace is too long a reply for an agent to read.
    fn scoped<'a>(&self, argv: &'a [String]) -> Result<Cow<'a, [String]>, Ran> {
        let picks = |word: &String| {
            let flag = word.split_once('=').map_or(word.as_str(), |(flag, _)| flag);
            matches!(flag, "--all" | "--by" | "--idle" | "--ws")
        };
        let history = argv.first().is_some_and(|word| word == "history");
        let Some(env) = self.env.as_ref() else {
            return Ok(Cow::Borrowed(argv));
        };

        if !self.next_major || !history || argv.iter().any(picks) {
            return Ok(Cow::Borrowed(argv));
        }

        let Some(name) = env.name.clone() else {
            return Err(Ran {
                code: 1,
                stdout: String::new(),
                stderr: "overbridge: not in a workspace: pass all or by\n".to_owned(),
            });
        };
        let mut scoped = argv.to_vec();

        scoped.extend(["--ws".to_owned(), name]);

        Ok(Cow::Owned(scoped))
    }

    #[must_use]
    pub fn with_history(mut self, history: ServeHistory) -> Self {
        self.history = history;
        self
    }

    /// Without it, `status`, `config get` and `repo ls` go to the child.
    #[must_use]
    pub fn with_env(mut self, env: Option<Env>) -> Self {
        self.env = env;
        self
    }

    /// None when `ob-cli` cannot judge.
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

    /// `comment-recommend` is never run by a child; approval need comes from the workspace's scaffold marker, as the
    /// agent hook reads it.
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

    /// Never run by a child.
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
                vocabulary: env.vocabulary,
                root: &env.root,
                meta: &meta,
                name: env.name.as_deref(),
                now_ms,
                alive: ob_fs::liveness::pid_alive,
            },
        );

        Ran {
            code: reply.code,
            stdout: reply.stdout,
            stderr: reply.stderr,
        }
    }

    /// Never run by a child, except that `ingest` asks it for `pr context --full --json`. None for any other word.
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

    /// The child has no `guard ls|show|propose|draft`. None for other words.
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
                vocabulary: env.vocabulary,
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

    fn served(&self, argv: &[String], serve: ServeHistory) -> Ran {
        let Some(meta) = self.meta.as_deref() else {
            return Ran {
                code: 1,
                stdout: String::new(),
                stderr: "overbridge: cannot find the overbridge root\n".to_owned(),
            };
        };
        let served = serve(argv, meta, self.vocabulary);

        Ran {
            code: served.code,
            stdout: served.out,
            stderr: served.err,
        }
    }

    /// The reply to a command this process serves; none hands it to the fallback.
    fn here(&self, argv: &[String]) -> Option<Ran> {
        match argv.first().map(String::as_str) {
            Some("history") if self.on("history") => Some(self.served(argv, self.history)),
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
        match self.scoped(argv) {
            Ok(argv) => self.here(&argv).unwrap_or_else(|| self.fallback.run(&argv)),
            Err(refused) => refused,
        }
    }

    fn run_until(&self, argv: &[String], stop: &AtomicBool) -> Ran {
        match self.scoped(argv) {
            Ok(argv) => self
                .here(&argv)
                .unwrap_or_else(|| self.fallback.run_until(&argv, stop)),
            Err(refused) => refused,
        }
    }

    fn delivered(&self, receipt: &str) {
        self.fallback.delivered(receipt);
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

        InProcess::new(
            Some(meta),
            enabled(Some(commands)),
            Box::new(Child),
            ob_provider_all::PROVIDERS.vocabulary(),
        )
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

    #[rstest]
    #[case::own_workspace(true, "history --json", &["alpha"])]
    #[case::own_workspace_in_a_window(true, "history --json --hours 9000000", &["alpha"])]
    #[case::all(true, "history --all --json", &["alpha", "beta-2", "gamma"])]
    #[case::another_workspace(true, "history --ws=gamma --json", &["gamma"])]
    #[case::before_next_major(false, "history --json", &["alpha", "beta-2", "gamma"])]
    #[case::all_before_next_major(false, "history --all --json", &["alpha", "beta-2", "gamma"])]
    fn a_history_call_is_scoped_to_its_workspace_behind_next_major(
        #[case] next_major: bool,
        #[case] argv: &str,
        #[case] expected: &[&str],
    ) {
        let (_dir, env) = root_with("");
        let env = env.map(|env| Env {
            name: Some("alpha".to_owned()),
            ..env
        });

        let ran = native("history")
            .with_env(env)
            .with_next_major(next_major)
            .run(&words(argv));

        let rows: Vec<serde_json::Value> = serde_json::from_str(&ran.stdout).unwrap();
        let listed: Vec<&str> = rows.iter().filter_map(|row| row["ws"].as_str()).collect();
        assert_eq!(listed, expected);
    }

    #[test]
    fn a_grouped_history_call_is_not_scoped() {
        let (_dir, env) = root_with("");
        let exec = native("history").with_env(env).with_next_major(true);

        assert_eq!(
            exec.run(&words("history --by hooks")).stdout,
            golden("hooks.txt")
        );
    }

    #[test]
    fn a_history_call_outside_a_workspace_names_the_flags_to_pass() {
        let (_dir, env) = root_with("");
        let env = env.map(|env| Env { name: None, ..env });
        let exec = native("history").with_env(env).with_next_major(true);

        assert_eq!(
            exec.run(&words("history --json")).stderr,
            "overbridge: not in a workspace: pass all or by\n"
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
            ob_provider_all::PROVIDERS.vocabulary(),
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
            ob_provider_all::PROVIDERS.vocabulary(),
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
            ob_provider_all::PROVIDERS.vocabulary(),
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
        assert_eq!(
            exec.run(&words("local-review status")).stdout,
            "w is not listed in the Local review tab: it has no local-review mark. Run local_review_ready.\n"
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
            ob_provider_all::PROVIDERS.vocabulary(),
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
    fn ingest_stores_the_threads_of_the_context_the_child_printed() {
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
            ob_provider_all::PROVIDERS.vocabulary(),
        );
        let context = r#"{"pr":"o/r#7","threads":[{"id":"T1","path":"a.ts","line":4,"bot":true,"comments":[{"author":"copilot-pull-request-reviewer[bot]","bot":true,"body":"Use a Set here."}]},{"id":"T2","path":"b.ts","line":1,"bot":false,"comments":[{"author":"alice","bot":false,"body":"ok"}]}]}"#;
        let exec = InProcess::new(
            Some(PathBuf::new()),
            enabled(Some("")),
            Box::new(Context(context)),
            ob_provider_all::PROVIDERS.vocabulary(),
        )
        .with_env(env);
        let ran = exec.run(&words("findings ingest"));

        assert_eq!(ran.code, 0, "{}", ran.stderr);
        assert!(
            ran.stdout
                .starts_with("{\"recorded\":2,\"pr\":7,\"findings\":[{\"id\":\"b-"),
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
            ob_provider_all::PROVIDERS.vocabulary(),
        );

        assert_eq!(exec.run(&words("history --by hooks --json")).code, 0);
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 0);
        assert_eq!(exec.run(&words("history --ws nosuch")).code, 1);
        assert_eq!(exec.run(&words("logs ls")).code, 9);
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
    }
}
