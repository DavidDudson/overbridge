//! `decorators run` against the TypeScript CLI's recorded output.
//!
//! `tests/golden/decorators-run.json` holds each case's args, start files, output and leftovers over
//! `tests/golden/decorators-run-root` (frozen; edit by hand). `@NOW@` is the run's clock, `@PID@` this live
//! process.

use ob_provider_github_actions_run::CI;
use std::collections::BTreeMap;
use std::error::Error;
use std::path::{Path, PathBuf};

use ob_cli::Env;
use ob_work::{Exit, Io, run};
use pretty_assertions::assert_eq;
use regex::Regex;
use serde::Deserialize;

/// The bots the binaries link.
const BOTS: ob_prlist::Bots = ob_prlist::Bots(&[
    ob_provider_copilot_run::BOT,
    ob_provider_coderabbit_run::BOT,
]);

type Res<T> = Result<T, Box<dyn Error>>;

const NOW: u64 = 1_797_425_304_901;

#[derive(Deserialize)]
struct Case {
    name: String,
    args: Vec<String>,
    files: BTreeMap<String, String>,
    #[serde(default)]
    drop: Vec<String>,
    stdout: String,
    stderr: String,
    code: i32,
    after: BTreeMap<String, Option<String>>,
}

fn golden() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden")
}

fn copy(from: &Path, to: &Path) -> Res<()> {
    std::fs::create_dir_all(to)?;

    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());

        if entry.file_type()?.is_dir() {
            copy(&entry.path(), &target)?;
        } else {
            std::fs::copy(entry.path(), &target)?;
        }
    }

    Ok(())
}

/// The clock and the pids are the only things that differ between runs.
fn norm(at: &Regex, text: &str) -> String {
    let text = at.replace_all(text, r#""at":0"#);

    Regex::new(r#""pid":\d+"#).map_or_else(
        |_| text.to_string(),
        |pid| pid.replace_all(&text, r#""pid":0"#).into_owned(),
    )
}

/// What a run leaves, as the recorder listed it: every file and folder but the config, the inputs, the job rows and the files that steer the command.
fn left(
    root: &Path,
    dir: &Path,
    seen: &mut BTreeMap<String, Option<String>>,
    at: &Regex,
) -> Res<()> {
    let mut names: Vec<_> = std::fs::read_dir(dir)?.collect::<Result<_, _>>()?;

    names.sort_by_key(std::fs::DirEntry::file_name);

    for entry in names {
        let path = entry.path();
        let rel = path.strip_prefix(root)?.to_string_lossy().into_owned();
        let steering = ["out-", "err-", "code-"]
            .iter()
            .any(|head| rel.starts_with(head));

        if rel == "config.yml"
            || rel.contains(".input.json")
            || rel.contains("job-history")
            || steering
        {
            continue;
        }

        if entry.file_type()?.is_dir() {
            if rel != ".overbridge" && rel != ".overbridge/decorators" {
                seen.insert(format!("{rel}/"), None);
            }
            left(root, &path, seen, at)?;
        } else {
            let text =
                std::fs::read_to_string(&path)?.replace(root.to_string_lossy().as_ref(), "<ROOT>");

            seen.insert(rel, Some(norm(at, &text)));
        }
    }

    Ok(())
}

#[test]
fn a_run_prints_and_leaves_what_typescript_does() -> Res<()> {
    let cases: Vec<Case> = serde_json::from_str(&std::fs::read_to_string(
        golden().join("decorators-run.json"),
    )?)?;
    let at = Regex::new(r#""at":\d+"#)?;

    assert!(cases.len() > 20, "{}", cases.len());

    for case in cases {
        let dir = tempfile::tempdir()?;
        let root = dir.path().canonicalize()?;

        copy(&golden().join("decorators-run-root"), &root)?;

        for gone in &case.drop {
            std::fs::remove_file(root.join(gone))?;
        }

        for (file, text) in &case.files {
            let path = root.join(file);
            let text = text
                .replace("@NOW@", &NOW.to_string())
                .replace("@PID@", &std::process::id().to_string());

            std::fs::create_dir_all(path.parent().ok_or("no parent")?)?;
            std::fs::write(path, text)?;
        }
        let env = Env {
            cwd: root.clone(),
            root: root.clone(),
            name: Some("ws".to_owned()),
            vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
        };
        let words: Vec<String> = std::iter::once("decorators".to_owned())
            .chain(case.args.iter().cloned())
            .collect();
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let exit = run(
            (&env, BOTS),
            &words,
            (
                ob_provider::registry![],
                CI.runs,
                ob_provider_github_run::FORGE,
                &[],
            ),
            &mut Io {
                now_ms: NOW,
                out: &mut out,
                err: &mut err,
            },
        );
        let mut after = BTreeMap::new();

        left(&root, &root, &mut after, &at)?;

        assert_eq!(exit, Exit::Code(case.code), "{}", case.name);
        assert_eq!(String::from_utf8(out)?, case.stdout, "{}", case.name);
        assert_eq!(
            String::from_utf8(err)?.replace(root.to_string_lossy().as_ref(), "<ROOT>"),
            case.stderr,
            "{}",
            case.name
        );
        let want: BTreeMap<String, Option<String>> = case
            .after
            .iter()
            .map(|(file, text)| (file.clone(), text.as_ref().map(|body| norm(&at, body))))
            .collect();

        assert_eq!(after, want, "{}", case.name);
    }

    Ok(())
}
