//! Replays `golden/cases.json`, recorded from the TypeScript `mods` command over fixture folders: what it printed, and the files it left.

use std::collections::BTreeMap;
use std::error::Error;
use std::fs;
use std::os::unix::fs::symlink;
use std::path::Path;

use ob_mods::{Env, Run, Runner, run};
use pretty_assertions::assert_eq;
use serde::Deserialize;

const PLACEHOLDER: &str = concat!("{", "dir", "}");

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
    bundled: bool,
    #[serde(rename = "bundledEnabled")]
    bundled_enabled: bool,
    #[serde(rename = "underAgent")]
    under_agent: bool,
    code: i32,
    text: String,
    changed: BTreeMap<String, Option<String>>,
}

/// The fake `claude` and `git`: a plugin folder holding a `BAD` file fails validation, and a mod's `ORIGIN` file is its remote.
#[derive(Debug)]
struct Fake;

impl Runner for Fake {
    fn run(&self, argv: &[&str], cwd: Option<&Path>) -> Run {
        let said = |ok: bool, stdout: &str, stderr: &str| Run {
            ok,
            stdout: stdout.to_owned(),
            stderr: stderr.to_owned(),
        };

        match argv {
            ["claude", _, _, dir] if Path::new(dir).join("BAD").exists() => {
                said(false, "", "plugin.json: name is invalid")
            }
            ["claude", ..] => said(true, "valid", ""),
            ["git", "remote", ..] => cwd
                .and_then(|dir| fs::read_to_string(dir.join("ORIGIN")).ok())
                .map_or_else(
                    || said(false, "", "no origin"),
                    |url| said(true, &format!("{url}\n"), ""),
                ),
            _ => said(false, "", "unexpected command"),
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
        format!(
            "mods-dir: {}/mods\nbundled-mods: {}\n",
            root.display(),
            case.bundled_enabled
        ),
    )?;

    Ok(())
}

#[test]
fn the_served_words_print_what_typescript_printed() -> Res<()> {
    let golden: Golden = serde_json::from_str(include_str!("golden/cases.json"))?;

    for case in &golden.cases {
        let dir = tempfile::tempdir()?;
        let root = dir.path().canonicalize()?;
        let shown = root.display().to_string();

        write_world(&root, case, &shown)?;
        let before = snapshot(&root, &shown)?;
        let bundled = root.join("bundled");
        let home = root.join("home");
        let reply = run(
            &case.argv,
            &Env {
                root: &root,
                home: &home,
                claude_config: None,
                bundled: case.bundled.then_some(bundled.as_path()),
                under_agent: case.under_agent,
                runner: &Fake,
            },
        )
        .ok_or_else(|| format!("{}: a served word replies", case.name))?;
        let printed = if reply.code == 0 {
            &reply.stdout
        } else {
            &reply.stderr
        };

        assert_eq!(reply.code, case.code, "{}: exit code", case.name);
        assert_eq!(
            printed.replace(&shown, PLACEHOLDER),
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
        let want: BTreeMap<String, Option<String>> = case.changed.clone();

        assert_eq!(changed, want, "{}: files changed", case.name);
    }

    Ok(())
}

/// A runner that records every program it is asked to run.
#[derive(Debug, Default)]
struct Recording {
    asked: std::cell::RefCell<Vec<String>>,
}

impl Runner for Recording {
    fn run(&self, argv: &[&str], _cwd: Option<&Path>) -> Run {
        self.asked.borrow_mut().push(argv.join(" "));

        Run {
            ok: true,
            stdout: String::new(),
            stderr: String::new(),
        }
    }
}

#[test]
fn an_overridden_bundled_mod_is_not_validated() -> Res<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path().canonicalize()?;
    let manifest = |name: &str| format!("{{\"name\":\"{name}\"}}");
    let market = |folder: &str| {
        format!("{{\"plugins\":[{{\"name\":\"panel\",\"source\":\"./{folder}\"}}]}}")
    };

    for (folder, market_dir) in [("mods/mine", "mods"), ("bundled/panel", "bundled")] {
        let plugin = root.join(folder).join(".claude-plugin");

        fs::create_dir_all(&plugin)?;
        fs::create_dir_all(root.join(market_dir).join(".claude-plugin"))?;
        fs::write(plugin.join("plugin.json"), manifest("panel"))?;
        fs::write(
            root.join(market_dir)
                .join(".claude-plugin/marketplace.json"),
            market(folder.rsplit('/').next().unwrap_or_default()),
        )?;
    }
    fs::write(
        root.join("config.yml"),
        format!("mods-dir: {}/mods\n", root.display()),
    )?;
    let runner = Recording::default();
    let bundled = root.join("bundled");
    let home = root.join("home");
    let reply = run(
        &["ls".to_owned()],
        &Env {
            root: &root,
            home: &home,
            claude_config: None,
            bundled: Some(&bundled),
            under_agent: false,
            runner: &runner,
        },
    )
    .ok_or("ls replies")?;

    assert_eq!(reply.code, 0);
    assert_eq!(
        runner
            .asked
            .borrow()
            .iter()
            .filter(|call| call.contains("bundled"))
            .count(),
        0,
        "no validation of the overridden bundled mod"
    );

    Ok(())
}
