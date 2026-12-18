//! Replays `golden/install-cases.json`, recorded from the TypeScript `mods` command: what `install`, `update` and the argument errors printed, and the files left.

use std::collections::BTreeMap;
use std::error::Error;
use std::fs;
use std::os::unix::fs::symlink;
use std::path::Path;

use ob_mods::{Env, Run, Runner, run};
use pretty_assertions::assert_eq;
use serde::Deserialize;

const PLACEHOLDER: &str = concat!("{", "dir", "}");
const HEAD_FILE: &str = ".git/HEADREF";

type Res<Item> = Result<Item, Box<dyn Error>>;

#[derive(Debug, Deserialize)]
struct Golden {
    cases: Vec<Case>,
}

#[derive(Debug, Deserialize)]
struct Case {
    name: String,
    argv: Vec<String>,
    dirs: Vec<String>,
    files: BTreeMap<String, String>,
    links: BTreeMap<String, String>,
    sources: BTreeMap<String, BTreeMap<String, String>>,
    #[serde(rename = "underAgent")]
    under_agent: bool,
    code: i32,
    text: String,
    changed: BTreeMap<String, Option<String>>,
}

/// The fake `claude` and `git`. A folder holding `BAD` fails validation; `git clone` writes the case's source named like the URL's last segment;
/// `PULL_FAIL`, `PULL_APPLY` (files the pull writes), `PULL_OUT`, `RESET_FAIL` and `NO_HEAD` files in a mod steer its `git` answers.
#[derive(Debug)]
struct Fake<'case> {
    sources: &'case BTreeMap<String, BTreeMap<String, String>>,
}

fn said(ok: bool, stdout: &str, stderr: &str) -> Run {
    Run {
        ok,
        stdout: stdout.to_owned(),
        stderr: stderr.to_owned(),
    }
}

fn applied(dir: &Path) -> BTreeMap<String, String> {
    fs::read_to_string(dir.join("PULL_APPLY"))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

/// A pull: the files it brings (only when the mod asks for them), and what git printed.
fn pulled(dir: &Path) -> Res<Run> {
    if dir.join("PULL_APPLY").exists() {
        for (name, text) in &applied(dir) {
            fs::write(dir.join(name), text)?;
        }
        fs::write(dir.join(HEAD_FILE), "def456")?;
    }
    let out = fs::read_to_string(dir.join("PULL_OUT"))
        .unwrap_or_else(|_| "Already up to date.".to_owned());

    Ok(said(true, &format!("{out}\n"), ""))
}

impl Fake<'_> {
    fn clone_into(&self, url: &str, dest: &Path) -> Res<Run> {
        let name = url
            .trim_end_matches('/')
            .rsplit([':', '/'])
            .next()
            .unwrap_or_default()
            .trim_end_matches(".git");
        let Some(files) = self.sources.get(name) else {
            return Ok(said(
                false,
                "",
                &format!("fatal: repository '{url}' not found"),
            ));
        };

        fs::create_dir_all(dest.join(".git"))?;
        for (name, text) in files {
            let path = dest.join(name);

            fs::create_dir_all(path.parent().ok_or("a file has a folder")?)?;
            fs::write(path, text)?;
        }

        Ok(said(true, "", ""))
    }

    fn git(&self, argv: &[&str], dir: &Path) -> Res<Run> {
        Ok(match argv {
            ["git", "clone", url, dest] => self.clone_into(url, Path::new(dest))?,
            ["git", "rev-parse", ..] if dir.join("NO_HEAD").exists() => {
                said(false, "", "fatal: no head")
            }
            ["git", "rev-parse", ..] => {
                let head =
                    fs::read_to_string(dir.join(HEAD_FILE)).unwrap_or_else(|_| "abc123".to_owned());

                said(true, &format!("{head}\n"), "")
            }
            ["git", "pull", ..] if dir.join("PULL_FAIL").exists() => {
                said(false, "", "fatal: Not possible to fast-forward, aborting.")
            }
            ["git", "pull", ..] => pulled(dir)?,
            ["git", "reset", _, head] => {
                if dir.join("RESET_FAIL").exists() {
                    return Ok(said(false, "", "error: Entry would be overwritten"));
                }
                for name in applied(dir).keys() {
                    fs::remove_file(dir.join(name)).unwrap_or_default();
                }
                fs::write(dir.join(HEAD_FILE), head)?;

                said(true, "", "")
            }
            _ => said(false, "", &format!("unexpected {}", argv.join(" "))),
        })
    }
}

impl Runner for Fake<'_> {
    fn run(&self, argv: &[&str], cwd: Option<&Path>) -> Run {
        match argv {
            ["claude", _, _, dir] if Path::new(dir).join("BAD").exists() => {
                said(false, "", "plugin.json: name is invalid")
            }
            ["claude", ..] => said(true, "valid", ""),
            _ => self
                .git(argv, cwd.unwrap_or_else(|| Path::new("")))
                .unwrap_or_else(|fault| said(false, "", &fault.to_string())),
        }
    }
}

/// Every file, link and folder under `root` by path, with a file's text, a link's target and a folder's marker.
fn snapshot(root: &Path, shown: &str) -> Res<BTreeMap<String, String>> {
    let mut found = BTreeMap::new();
    let mut pending = vec![root.to_path_buf()];

    while let Some(dir) = pending.pop() {
        for entry in fs::read_dir(&dir)? {
            let path = entry?.path();
            let kind = fs::symlink_metadata(&path)?.file_type();
            let name = path.strip_prefix(root)?.display().to_string();
            let text = if kind.is_symlink() {
                format!("-> {}", fs::read_link(&path)?.display()).replace(shown, PLACEHOLDER)
            } else if kind.is_dir() {
                pending.push(path);
                "<dir>".to_owned()
            } else {
                fs::read_to_string(&path)?
            };

            found.insert(name, text);
        }
    }

    Ok(found)
}

fn write_world(root: &Path, case: &Case, shown: &str) -> Res<()> {
    for dir in &case.dirs {
        fs::create_dir_all(root.join(dir))?;
    }
    for (name, text) in &case.files {
        let path = root.join(name);

        fs::create_dir_all(path.parent().ok_or("a file has a folder")?)?;
        fs::write(path, text)?;
    }
    for (name, target) in &case.links {
        let path = root.join(name);

        fs::create_dir_all(path.parent().ok_or("a link has a folder")?)?;
        symlink(target.replace(PLACEHOLDER, shown), path)?;
    }
    fs::write(
        root.join("config.yml"),
        format!("mods-dir: {}/mods\n", root.display()),
    )?;

    Ok(())
}

#[test]
fn install_update_and_the_argument_errors_print_what_typescript_printed() -> Res<()> {
    let golden: Golden = serde_json::from_str(include_str!("golden/install-cases.json"))?;

    for case in &golden.cases {
        let dir = tempfile::tempdir()?;
        let root = dir.path().canonicalize()?;
        let shown = root.display().to_string();
        let argv: Vec<String> = case
            .argv
            .iter()
            .map(|word| word.replace(PLACEHOLDER, &shown))
            .collect();

        write_world(&root, case, &shown)?;
        let before = snapshot(&root, &shown)?;
        let home = root.join("home");
        let reply = run(
            &argv,
            &Env {
                root: &root,
                home: &home,
                claude_config: None,
                bundled: None,
                under_agent: case.under_agent,
                cwd: &root,
                runner: &Fake {
                    sources: &case.sources,
                },
            },
        );

        assert_eq!(reply.code, case.code, "{}: exit code", case.name);
        assert_eq!(
            format!("{}{}", reply.stdout, reply.stderr).replace(&shown, PLACEHOLDER),
            format!("{}\n", case.text),
            "{}: text",
            case.name
        );
        let after = snapshot(&root, &shown)?;
        let changed: BTreeMap<String, Option<String>> = before
            .keys()
            .chain(after.keys())
            .filter(|name| before.get(*name) != after.get(*name))
            .map(|name| (name.clone(), after.get(name).cloned()))
            .collect();

        assert_eq!(changed, case.changed, "{}: files changed", case.name);
    }

    Ok(())
}
