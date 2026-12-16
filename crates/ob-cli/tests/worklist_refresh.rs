//! `overbridge worklist refresh` over the fixture in `tests/refresh`, with its fake `gh` and `jira` scripts: the files in
//! `tests/refresh/expected` are what the TypeScript CLI writes (`test/worklist-refresh-parity.test.ts` fails when they go stale).

#[cfg(test)]
mod parity {
    use std::path::{Path, PathBuf};
    use std::process::Command;

    use ob_cli::refresh::Exit;
    use ob_cli::worklist_board::{Ctx, Out, Runner};
    use ob_cli::worklist_refresh::run_with;
    use ob_cli::worklist_values::Values;
    use ob_cli::{Env, Git};
    use pretty_assertions::assert_eq;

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

    fn refresh(env: &Env, vars: &[(&str, &str)]) -> (Exit, Vec<String>) {
        let vars: Vec<(String, String)> = vars
            .iter()
            .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
            .collect();
        let mut log = Vec::new();
        let values = Values::new(&env.meta());
        let ctx = Ctx {
            runner: &Scripts,
            values: &values,
            vars: &|key| {
                vars.iter()
                    .find(|(count, _)| count == key)
                    .map(|(_, value)| value.clone())
            },
            now: &|| 1_800_000_000_000,
        };
        let exit = run_with(env, &Committed, &ctx, &mut |line| log.push(line.to_owned()));

        (exit, log)
    }

    fn expected(name: &str) -> String {
        std::fs::read_to_string(fixture().join("expected").join(name)).unwrap()
    }

    #[test]
    fn the_cache_the_values_and_the_log_are_what_typescript_writes() {
        let (dir, env) = root();
        let config = dir.path().join("gh");
        let (exit, log) = refresh(&env, &[("GH_CONFIG_DIR", config.to_str().unwrap())]);
        let meta = env.meta();
        let read = |file: &str| unclocked(&std::fs::read_to_string(meta.join(file)).unwrap());

        assert_eq!(exit, Exit::Code(0));
        assert_eq!(format!("{}\n", log.join("\n")), expected("stderr.txt"));
        assert_eq!(read("worklist.json"), expected("worklist.json"));
        assert_eq!(read("values.json"), expected("values.json"));
    }

    #[test]
    fn a_gh_token_names_the_account_by_bun_hash() {
        let (dir, env) = root();
        let config = dir.path().join("gh");
        let (exit, log) = refresh(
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
        assert_eq!(read("worklist.json"), expected_token("worklist.json"));
        assert_eq!(read("values.json"), expected_token("values.json"));
    }
}
