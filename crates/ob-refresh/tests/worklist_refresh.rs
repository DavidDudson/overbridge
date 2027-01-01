//! `overbridge worklist refresh` over the fixture in `tests/refresh`, with its fake `gh` and `jira`
//! scripts: the files in `tests/refresh/expected` are what it writes.

#[cfg(test)]
mod parity {
    use std::path::{Path, PathBuf};
    use std::process::Command;

    use ob_env::Env;
    use ob_git::worktree::Git;
    use ob_refresh::refresh::Exit;
    use ob_refresh::worklist_board::{Out, Runner};
    use ob_refresh::worklist_port::WorkListProviders;
    use ob_refresh::worklist_refresh::{Ports, merge, run_with};
    use pretty_assertions::assert_eq;

    const WORK: WorkListProviders = &[
        ob_provider_github_issues_run::WORK,
        ob_provider_jira_run::WORK,
    ];
    /// The bots the binaries link.
    const BOTS: ob_prlist::Bots = ob_prlist::Bots(&[
        ob_provider_copilot_run::BOT,
        ob_provider_coderabbit_run::BOT,
    ]);

    fn fixture() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/refresh")
    }

    /// Runs the fixture's `bin/<program>` script in place of the real program.
    struct Scripts;

    impl Runner for Scripts {
        fn run(&self, cmd: &[String]) -> Out {
            let (program, args) = cmd.split_first().unwrap();
            let out = Command::new(fixture().join("bin").join(program))
                .args(args)
                .output()
                .unwrap();

            Out {
                ok: out.status.success(),
                stdout: String::from_utf8_lossy(&out.stdout).trim().to_owned(),
                stderr: String::from_utf8_lossy(&out.stderr).trim().to_owned(),
            }
        }
    }

    /// Serves `configs/<repo>.yml` as the repo's committed `overbridge.yml`.
    struct Committed;

    impl Git for Committed {
        fn head(&self, _: &Path) -> String {
            String::new()
        }

        fn changed(&self, _: &Path) -> Vec<String> {
            Vec::new()
        }

        fn toplevel(&self, _: &Path) -> Option<PathBuf> {
            None
        }

        fn show(&self, repo: &Path, spec: &str) -> Option<String> {
            assert_eq!(spec, "origin/main:overbridge.yml", "the committed file");
            let name = repo.file_name()?.to_str()?.strip_suffix(".git")?;

            std::fs::read_to_string(fixture().join("configs").join(format!("{name}.yml"))).ok()
        }
    }

    fn copy(from: &Path, to: &Path) {
        std::fs::create_dir_all(to).unwrap();

        for entry in std::fs::read_dir(from).unwrap() {
            let entry = entry.unwrap();
            let target = to.join(entry.file_name());

            if entry.file_type().unwrap().is_dir() {
                copy(&entry.path(), &target);
            } else {
                std::fs::copy(entry.path(), target).unwrap();
            }
        }
    }

    fn root() -> (tempfile::TempDir, Env) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("root");

        copy(&fixture().join("root"), &root);

        let env = Env {
            cwd: root.clone(),
            root: root.canonicalize().unwrap(),
            name: None,
            vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
        };

        (dir, env)
    }

    /// The clock is the only thing that differs between two runs.
    fn unclocked(text: &str) -> String {
        text.lines()
            .map(|line| match line.split_once("\"at\": ") {
                Some((indent, _)) => format!(
                    "{indent}\"at\": 0{}",
                    if line.ends_with(',') { "," } else { "" }
                ),
                None => line.to_owned(),
            })
            .collect::<Vec<_>>()
            .join("\n")
            + "\n"
    }

    fn seeded(env: &Env) -> serde_json::Value {
        let text = std::fs::read_to_string(env.meta().join("worklist.json")).unwrap();

        serde_json::from_str(&text).unwrap()
    }

    fn refresh(env: &Env, vars: &[(&str, &str)]) -> (Exit, Vec<String>, String) {
        let vars: Vec<(String, String)> = vars
            .iter()
            .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
            .collect();
        let previous = seeded(env);
        let held = std::cell::RefCell::new(String::new());
        let (exit, line) = run_with(
            env,
            &Committed,
            &Ports {
                bots: BOTS,
                runner: &Scripts,
                vars: &|key| {
                    vars.iter()
                        .find(|(count, _)| count == key)
                        .map(|(_, value)| value.clone())
                },
                now: &|| 1_800_000_000_000,
                ready: &|| Ok(()),
                forced: false,
                trackers: WORK,
                hand: &|body| {
                    let batch = &body["reads"];
                    let reads = serde_json::from_value(batch.clone()).unwrap();
                    let notes: Vec<String> = serde_json::from_value(body["notes"].clone()).unwrap();
                    let list = merge(Some(&previous), &notes, reads, body["at"].as_i64().unwrap());
                    *held.borrow_mut() = serde_json::to_string_pretty(&list).unwrap() + "\n";

                    Ok(list["rows"].as_array().unwrap().len())
                },
            },
        );

        (exit, line.into_iter().collect(), held.into_inner())
    }

    fn expected(name: &str) -> String {
        std::fs::read_to_string(fixture().join("expected").join(name)).unwrap()
    }

    #[test]
    fn the_cache_the_values_and_the_log_are_what_typescript_writes() {
        let (dir, env) = root();
        let config = dir.path().join("gh");
        let (exit, log, held) = refresh(&env, &[("GH_CONFIG_DIR", config.to_str().unwrap())]);
        let meta = env.meta();
        let read = |file: &str| unclocked(&std::fs::read_to_string(meta.join(file)).unwrap());

        assert_eq!(exit, Exit::Code(0));
        assert_eq!(format!("{}\n", log.join("\n")), expected("stderr.txt"));
        assert_eq!(unclocked(&held), expected("worklist.json"));
        assert_eq!(read("values.json"), expected("values.json"));
    }

    #[test]
    fn a_gh_token_names_the_account_by_bun_hash() {
        let (dir, env) = root();
        let config = dir.path().join("gh");
        let (exit, log, held) = refresh(
            &env,
            &[
                ("GH_CONFIG_DIR", config.to_str().unwrap()),
                ("GH_TOKEN", "t"),
            ],
        );
        let meta = env.meta();
        let read = |file: &str| unclocked(&std::fs::read_to_string(meta.join(file)).unwrap());
        let expected_token = |name: &str| {
            std::fs::read_to_string(fixture().join("expected-token").join(name)).unwrap()
        };

        assert_eq!(exit, Exit::Code(0));
        assert_eq!(
            format!("{}\n", log.join("\n")),
            expected_token("stderr.txt")
        );
        assert_eq!(unclocked(&held), expected_token("worklist.json"));
        assert_eq!(read("values.json"), expected_token("values.json"));
    }
    #[test]
    fn a_refresh_that_cannot_be_handed_over_says_so_and_passes() {
        let (dir, env) = root();
        let config = dir.path().join("gh");
        let before = seeded(&env);
        let (exit, line) = run_with(
            &env,
            &Committed,
            &Ports {
                bots: BOTS,
                runner: &Scripts,
                vars: &|key| (key == "GH_CONFIG_DIR").then(|| config.to_str().unwrap().to_owned()),
                now: &|| 1_800_000_000_000,
                ready: &|| Ok(()),
                forced: false,
                trackers: WORK,
                hand: &|_| Err("the server answered HTTP 500".to_owned()),
            },
        );

        assert_eq!(
            (exit, line.as_deref(), seeded(&env)),
            (
                Exit::Code(1),
                Some("worklist: not saved: the server answered HTTP 500"),
                before
            )
        );
    }

    #[test]
    fn no_board_is_read_when_the_server_cannot_take_the_result() {
        struct Unused;

        impl Runner for Unused {
            fn run(&self, cmd: &[String]) -> Out {
                panic!("read {cmd:?}");
            }
        }
        let (_dir, env) = root();
        let (exit, line) = run_with(
            &env,
            &Committed,
            &Ports {
                bots: BOTS,
                runner: &Unused,
                vars: &|_| None,
                now: &|| 1_800_000_000_000,
                ready: &|| Err("no server".to_owned()),
                forced: false,
                trackers: WORK,
                hand: &|_| Ok(0),
            },
        );

        assert_eq!(
            (exit, line.as_deref()),
            (Exit::Code(1), Some("worklist: not saved: no server"))
        );
    }
}
