//! Replays `tests/golden/cases.json`, recorded from the TypeScript `mods` and `upgrade` by `tests/golden/record-mods.ts`.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::error::Error;
use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

use ob_mods::{Ctx, Io, Run, Runner, run};
use serde::Deserialize;

type Outcome = Result<(), Box<dyn Error>>;

#[derive(Deserialize)]
struct Golden {
    now: u64,
    cases: Vec<Case>,
}

#[derive(Deserialize)]
struct Script {
    contains: String,
    ok: Option<bool>,
    stdout: Option<String>,
    stderr: Option<String>,
    once: Option<bool>,
    writes: Option<BTreeMap<String, String>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Case {
    name: String,
    kind: String,
    argv: Vec<String>,
    files: BTreeMap<String, String>,
    links: BTreeMap<String, String>,
    rules: Vec<Script>,
    bundled_enabled: bool,
    under_claude: bool,
    code: i32,
    out: Vec<String>,
    err: Option<String>,
    ran: Vec<String>,
    changed: BTreeMap<String, Option<String>>,
}

/// Answers each command from the first unused script whose text it contains, and writes the files that script says.
struct Scripted<'script> {
    base: &'script str,
    scripts: RefCell<Vec<(&'script Script, bool)>>,
    ran: RefCell<Vec<String>>,
}

impl Scripted<'_> {
    fn fill(&self, text: &str) -> String {
        text.replace("{dir}", self.base)
    }
}

impl Runner for Scripted<'_> {
    fn run(&self, cmd: &[String], _cwd: Option<&Path>) -> Run {
        let joined = cmd.join(" ").replace(self.base, "{dir}");

        self.ran.borrow_mut().push(joined.clone());
        let mut scripts = self.scripts.borrow_mut();
        let Some((script, used)) = scripts
            .iter_mut()
            .find(|(script, used)| !*used && joined.contains(&script.contains))
        else {
            return Run {
                ok: true,
                stdout: String::new(),
                stderr: String::new(),
            };
        };

        *used = script.once.unwrap_or(false);
        for (path, text) in script.writes.iter().flatten() {
            let target = PathBuf::from(self.fill(path));

            if let Some(parent) = target.parent() {
                drop(fs::create_dir_all(parent));
            }
            drop(fs::write(target, self.fill(text)));
        }

        Run {
            ok: script.ok.unwrap_or(true),
            stdout: self.fill(script.stdout.as_deref().unwrap_or_default()),
            stderr: self.fill(script.stderr.as_deref().unwrap_or_default()),
        }
    }
}

fn snapshot(root: &Path, dir: &Path, into: &mut BTreeMap<String, String>) -> Outcome {
    let mut entries: Vec<PathBuf> = fs::read_dir(dir)?
        .map(|entry| entry.map(|found| found.path()))
        .collect::<Result<_, _>>()?;

    entries.sort();
    for path in entries {
        let rel = path.strip_prefix(root)?.to_string_lossy().into_owned();
        let kind = fs::symlink_metadata(&path)?;

        if kind.is_symlink() {
            into.insert(rel, format!("-> {}", fs::read_link(&path)?.display()));
        } else if kind.is_dir() {
            into.insert(format!("{rel}/"), String::new());
            snapshot(root, &path, into)?;
        } else {
            into.insert(rel, fs::read_to_string(&path)?);
        }
    }

    Ok(())
}

fn tree(base: &Path) -> Result<BTreeMap<String, String>, Box<dyn Error>> {
    let mut into = BTreeMap::new();

    snapshot(base, base, &mut into)?;

    Ok(into)
}

fn lay_out(case: &Case, base: &Path, text: &str) -> Outcome {
    let fill = |value: &str| value.replace("{dir}", text);
    let config = format!(
        "mods-dir: {text}/mods\nbundled-mods: {}\n",
        case.bundled_enabled
    );

    fs::create_dir_all(base.join("root"))?;
    fs::write(base.join("root/config.yml"), config)?;
    for (rel, body) in &case.files {
        let path = base.join(fill(rel));

        fs::create_dir_all(path.parent().ok_or("a file with no folder")?)?;
        fs::write(path, fill(body))?;
    }
    for (rel, target) in &case.links {
        let path = base.join(rel);

        fs::create_dir_all(path.parent().ok_or("a link with no folder")?)?;
        symlink(fill(target), path)?;
    }

    Ok(())
}

/// What the case did: its exit code, lines, error, commands and changed files, with the folder written as `{dir}`.
type Seen = (
    i32,
    Vec<String>,
    Option<String>,
    Vec<String>,
    BTreeMap<String, Option<String>>,
);

fn replay(case: &Case, now: u64) -> Result<Seen, Box<dyn Error>> {
    let dir = tempfile::tempdir()?;
    let base = fs::canonicalize(dir.path())?;
    let text = base.to_string_lossy().into_owned();

    lay_out(case, &base, &text)?;
    let before = tree(&base)?;
    let scripted = Scripted {
        base: &text,
        scripts: RefCell::new(case.rules.iter().map(|script| (script, false)).collect()),
        ran: RefCell::new(Vec::new()),
    };
    let (lines, errors) = (RefCell::new(Vec::new()), RefCell::new(Vec::new()));
    let out = |line: &str| lines.borrow_mut().push(line.replace(&text, "{dir}"));
    let err = |line: &str| errors.borrow_mut().push(line.replace(&text, "{dir}"));
    let package = if case.kind == "upgrade" {
        "running"
    } else {
        "pkg"
    };
    let ctx = Ctx {
        root: base.join("root"),
        home: base.join("home"),
        claude_config: None,
        package: Some(base.join(package)),
        under_claude: case.under_claude,
        cli: vec!["CLI".to_owned()],
        now_ms: now,
    };
    let mut words = vec![case.kind.clone()];

    words.extend(case.argv.iter().map(|word| word.replace("{dir}", &text)));
    let code = run(
        &ctx,
        &scripted,
        &Io {
            out: &out,
            err: &err,
        },
        &words,
    );
    let after = tree(&base)?;
    let mut changed: BTreeMap<String, Option<String>> = after
        .iter()
        .filter(|(rel, body)| before.get(*rel) != Some(*body))
        .map(|(rel, body)| (rel.clone(), Some(body.replace(&text, "{dir}"))))
        .collect();

    changed.extend(
        before
            .keys()
            .filter(|rel| !after.contains_key(*rel))
            .map(|rel| (rel.clone(), None)),
    );
    let error = errors
        .borrow()
        .first()
        .map(|line| line.strip_prefix("overbridge: ").unwrap_or(line).to_owned());

    Ok((code, lines.take(), error, scripted.ran.take(), changed))
}

#[test]
fn mods_and_upgrade_match_the_typescript() -> Outcome {
    let golden: Golden = serde_json::from_str(include_str!("golden/cases.json"))?;
    let mut wrong = Vec::new();

    for case in &golden.cases {
        let want: Seen = (
            case.code,
            case.out.clone(),
            case.err.clone(),
            case.ran.clone(),
            case.changed.clone(),
        );
        let got = replay(case, golden.now)?;

        if got != want {
            wrong.push(format!("{}:\n  want {want:?}\n  got  {got:?}", case.name));
        }
    }

    assert!(
        wrong.is_empty(),
        "{} of {} cases differ:\n{}",
        wrong.len(),
        golden.cases.len(),
        wrong.join("\n")
    );

    Ok(())
}
