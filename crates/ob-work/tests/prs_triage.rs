//! `prs triage` against frozen TypeScript output in `tests/golden/prs-triage` (stdout and `pr-triage.json` over its fixture roots; `record.sh`).

use ob_provider_github_actions_run::CI;
use std::error::Error;
use std::path::{Path, PathBuf};

use ob_cli::Env;
use ob_work::{Exit, Io, run_with};
use pretty_assertions::assert_eq;

/// The bots the binaries link.
const BOTS: ob_prlist::Bots = ob_prlist::Bots(&[
    ob_provider_copilot_run::BOT,
    ob_provider_coderabbit_run::BOT,
]);

type Res<T> = Result<T, Box<dyn Error>>;

fn golden() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/prs-triage")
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

struct Listed(PathBuf);

impl ob_work::Server for Listed {
    fn post(&self, _path: &str, _body: &str) -> Option<(u16, String)> {
        None
    }

    fn get(&self, path: &str) -> Option<(u16, String)> {
        let kind = path.strip_prefix("/view/prlist/")?;

        std::fs::read_to_string(self.0.join(format!("prlist-{kind}.json")))
            .ok()
            .map(|text| (200, text))
    }
}

/// What the command did over a copy of `source`, in the layout of `record.sh`: the exit, stderr, stdout and the record it wrote.
fn did(source: &str, args: &[&str]) -> Res<String> {
    let dir = tempfile::tempdir()?;
    let root = dir.path().canonicalize()?;

    copy(&golden().join(source), &root)?;
    let env = Env {
        cwd: root.clone(),
        root: root.clone(),
        name: None,
        vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
    };
    let words: Vec<String> = args.iter().map(|word| (*word).to_owned()).collect();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let exit = run_with(
        (&env, BOTS),
        &words,
        &Listed(env.meta()),
        (
            ob_provider::registry![],
            CI.runs,
            ob_provider_github_run::FORGE,
            &[],
        ),
        &mut Io {
            now_ms: 1_797_425_304_901,
            out: &mut out,
            err: &mut err,
        },
    );
    let Exit::Code(code) = exit else {
        return Err("fell back to TypeScript".into());
    };
    let record = std::fs::read_to_string(root.join(".overbridge/pr-triage.json"))
        .unwrap_or_else(|_| "(none)\n".to_owned());
    let text = format!(
        "exit {code}\n{}\n--- out\n{}--- record\n{record}",
        String::from_utf8(err)?.trim_end(),
        String::from_utf8(out)?,
    );
    let at = |line: &str| -> String {
        let bare = line.trim_start();

        if bare.starts_with("\"at\": \"") && line.len().saturating_sub(bare.len()) <= 2 {
            let indent = line
                .get(..line.len().saturating_sub(bare.len()))
                .unwrap_or_default();
            let comma = if bare.ends_with(',') { "," } else { "" };

            format!("{indent}\"at\": \"<at>\"{comma}")
        } else {
            line.to_owned()
        }
    };
    let lines: Vec<String> = text.lines().map(at).collect();

    Ok(format!("{}\n", lines.join("\n")).replace(root.to_str().ok_or("root")?, "@ROOT@"))
}

#[test]
fn triage_prints_and_records_what_typescript_does() -> Res<()> {
    for (name, source, args) in [
        ("plain", "root", vec!["prs", "triage", "--cached"]),
        ("json", "root", vec!["prs", "triage", "--cached", "--json"]),
        ("bad-flag", "root", vec!["prs", "triage", "--force"]),
        ("never", "root-empty", vec!["prs", "triage", "--cached"]),
    ] {
        let want = std::fs::read_to_string(golden().join(format!("{name}.txt")))?;

        assert_eq!(did(source, &args)?, want, "{name}");
    }

    Ok(())
}
