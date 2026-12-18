//! `top refresh` against the TypeScript CLI's cache files: the `top-refresh*.json` files in `tests/golden` are what
//! `overbridge top refresh` writes over the `top-root` fixture (`test/top-refresh-parity.test.ts` fails when they go stale).

#[cfg(test)]
mod claimed_prs {
    use std::path::{Path, PathBuf};
    use std::time::Duration;

    use ob_cli::Env;
    use ob_cli::prlist_refresh::{Done, Gh};
    use ob_cli::refresh::Exit;
    use ob_cli::top_refresh::run_with;
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    /// A `gh` that answers from the files `top-pr-gh/gh` reads: the same ones the TypeScript parity test serves.
    struct FileGh {
        dir: PathBuf,
    }

    impl Gh for FileGh {
        fn run(&self, cmd: &[String], _limit: Duration) -> Option<Done> {
            let words: Vec<&str> = cmd.iter().map(String::as_str).collect();
            let file = match words.as_slice() {
                ["gh", "pr", "view", number, ..] => format!("view-{number}.json"),
                ["gh", "api", "graphql", rest @ ..] => {
                    let number = rest.iter().find_map(|word| word.strip_prefix("number="))?;

                    format!("threads-{number}.json")
                }
                ["gh", "api", path, ..] if path.starts_with("repos/") => {
                    format!("rest-{}.json", path.rsplit('/').next()?)
                }
                _ => return None,
            };
            let found = std::fs::read_to_string(self.dir.join(file)).ok();

            Some(Done {
                ok: found.is_some(),
                code: Some(i32::from(found.is_none())),
                stdout: found.unwrap_or_default().trim().to_owned(),
                stderr: String::new(),
            })
        }

        fn var(&self, _key: &str) -> Option<String> {
            None
        }

        fn now(&self) -> i64 {
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .ok()
                .and_then(|elapsed| i64::try_from(elapsed.as_millis()).ok())
                .unwrap_or_default()
        }
    }

    fn golden() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden")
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

    /// `masked` in `test/top-refresh-prs-parity.test.ts`.
    fn masked(text: &str, root: &str, ws: &str) -> String {
        text.lines()
            .map(|line| {
                if line.starts_with("  \"at\": ") {
                    "  \"at\": 0,".to_owned()
                } else if ws == "restopen" && line.starts_with("  \"restCheckedAt\": ") {
                    let comma = if line.ends_with(',') { "," } else { "" };

                    format!("  \"restCheckedAt\": 0{comma}")
                } else {
                    line.replace(root, "<root>")
                }
            })
            .collect::<Vec<_>>()
            .join("\n")
            + "\n"
    }

    #[rstest]
    #[case("single")]
    #[case("failing")]
    #[case("stack")]
    #[case("merged")]
    #[case("two")]
    #[case("restmerged")]
    #[case("restopen")]
    #[case("restrecent")]
    #[case("nourl")]
    fn writes_what_typescript_writes(#[case] ws: &str) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap().join("root");
        copy(&golden().join("top-pr-root"), &root);
        let env = Env {
            cwd: root.clone(),
            root: root.clone(),
            name: None,
        };
        let gh = FileGh {
            dir: golden().join("top-pr-gh"),
        };
        let mut logged = Vec::new();

        let exit = run_with(&env, &["--ws", ws], &gh, &mut |line| {
            logged.push(line.to_owned());
        });
        let written =
            std::fs::read_to_string(root.join(format!(".overbridge/top/{ws}.json"))).unwrap();
        let cache: serde_json::Value = serde_json::from_str(&written).unwrap();
        let message: Vec<String> = cache
            .get("message")
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned)
            .into_iter()
            .collect();

        assert_eq!(
            (exit, logged, masked(&written, root.to_str().unwrap(), ws)),
            (
                Exit::Code(0),
                message,
                std::fs::read_to_string(golden().join(format!("top-refresh-prs/{ws}.json")))
                    .unwrap()
            )
        );
    }
}

#[cfg(test)]
mod parity {
    use std::path::{Path, PathBuf};

    use ob_cli::refresh::{Exit, run};
    use ob_cli::{Env, GitCli};
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    fn golden() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden")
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

    #[rstest]
    #[case(&["top", "refresh", "--ws", "ws"], "ws", "top-refresh.json")]
    #[case(&["top", "refresh", "--force", "--ws", "ws"], "ws", "top-refresh.json")]
    #[case(&["top", "refresh", "--ws", "bare"], "bare", "top-refresh-bare.json")]
    fn writes_what_typescript_writes(#[case] args: &[&str], #[case] ws: &str, #[case] file: &str) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap().join("root");
        copy(&golden().join("top-root"), &root);
        let env = Env {
            cwd: root.clone(),
            root: root.clone(),
            name: None,
        };
        let args: Vec<String> = args.iter().map(|arg| (*arg).to_owned()).collect();
        let mut logged = Vec::new();

        let exit = run(&env, &GitCli, &args, &mut |line| {
            logged.push(line.to_owned());
        });
        let written =
            std::fs::read_to_string(root.join(format!(".overbridge/top/{ws}.json"))).unwrap();
        let masked: Vec<&str> = written
            .lines()
            .map(|line| {
                if line.starts_with("  \"at\": ") {
                    "  \"at\": 0,"
                } else {
                    line
                }
            })
            .collect();

        assert_eq!(
            (exit, logged.is_empty(), masked.join("\n") + "\n"),
            (
                Exit::Code(0),
                true,
                std::fs::read_to_string(golden().join(file)).unwrap()
            )
        );
    }

    #[test]
    fn a_command_it_does_not_serve_is_left_to_typescript() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap().join("root");
        copy(&golden().join("top-root"), &root);
        let env = Env {
            cwd: root.clone(),
            root,
            name: None,
        };
        let args = ["top".to_owned(), "refresh".to_owned()];

        assert_eq!(run(&env, &GitCli, &args, &mut |_| {}), Exit::Fallback);
    }
}
