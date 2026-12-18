//! `top refresh` against the TypeScript CLI's cache files: the `top-refresh*.json` files in `tests/golden` are what
//! `overbridge top refresh` writes over the `top-root` fixture (`test/top-refresh-parity.test.ts` fails when they go stale).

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
