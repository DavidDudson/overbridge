//! Every case in `golden/cases.txt` over a fresh fixture root, compared with what the TypeScript CLI printed and left in `state.json`.

mod common;

use common::{Res, drive, golden_dir, world};
use ob_mux::exec::{Exec, Outcome};
use ob_mux::tmux::{Client, Options};
use pretty_assertions::assert_eq;

/// The package folder the recordings ran from: the repository root.
fn package_dir() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// `@ROOT@`, `@PKG@`, `<sha>` and `<at>` for what varies between runs, as `record.sh` writes them.
fn redact(text: &str, root: &str, package: &str) -> Res<String> {
    let rooted = text.replace(root, "@ROOT@").replace(package, "@PKG@");
    let launched = regex::Regex::new("pid=[0-9]+ ppid=[0-9]+")?.replace_all(&rooted, "pid=<pid> ppid=<ppid>");
    let shas = regex::Regex::new("[0-9a-f]{40}")?.replace_all(&launched, "<sha>");

    Ok(regex::Regex::new("20[0-9]{2}-[0-9]{2}-[0-9]{2}T[0-9:.]+Z")?
        .replace_all(&shas, "<at>")
        .into_owned())
}

/// A multiplexer with no session, as the recordings ran: every tmux call fails.
struct NoTmux;

impl Exec for NoTmux {
    fn run(&self, _cmd: &[String]) -> Outcome {
        Outcome::failure("")
    }
}

/// Inside a tmux whose server is gone, as the `newtab` recordings ran: every call fails the way tmux words it.
struct GoneTmux;

impl Exec for GoneTmux {
    fn run(&self, _cmd: &[String]) -> Outcome {
        Outcome::failure("error connecting to /tmp/ob-golden (No such file or directory)")
    }
}

/// The tmux the `up` recordings ran against: a stub that logs its words and has a session only while `tmux.alive` exists.
struct StubTmux {
    alive: bool,
    heard: std::rc::Rc<std::cell::RefCell<Vec<String>>>,
}

impl Exec for StubTmux {
    fn run(&self, cmd: &[String]) -> Outcome {
        self.heard.borrow_mut().push(cmd.get(1..).unwrap_or_default().join(" "));

        if cmd.get(1).map(String::as_str) == Some("has-session") && !self.alive {
            return Outcome::failure("");
        }

        Outcome::success("")
    }
}

/// What the `new` cases keep after the scaffold: the trust files, as `record.sh` lists them.
fn trust_files(root: &std::path::Path) -> String {
    ["claude-config/.claude.json", "agy-settings.json"]
        .iter()
        .filter_map(|file| {
            std::fs::read_to_string(root.join(file))
                .ok()
                .map(|body| format!("--- file {file}\n{body}"))
        })
        .collect()
}

/// The names in `folder` of `root` that end in `suffix`, as `folder/name`.
fn named(root: &std::path::Path, folder: &str, suffix: &str) -> Res<Vec<String>> {
    let Ok(entries) = std::fs::read_dir(root.join(folder)) else {
        return Ok(Vec::new());
    };
    let mut names = Vec::new();

    for entry in entries {
        names.push(entry?.file_name().to_string_lossy().into_owned());
    }

    Ok(names
        .into_iter()
        .filter(|name| name.ends_with(suffix))
        .map(|name| format!("{folder}/{name}"))
        .collect())
}

/// The files a scaffold writes under `root`, sorted as `record.sh` lists them.
fn scaffold_names(root: &std::path::Path) -> Res<Vec<String>> {
    let mut found: Vec<String> = Vec::new();

    for name in named(root, "", "")? {
        let name = name.trim_start_matches('/').to_owned();

        if name.starts_with('.') {
            continue;
        }

        for file in [
            "CLAUDE.md",
            "AGENTS.md",
            ".claude/settings.json",
            ".agents/hooks.json",
        ] {
            if root.join(&name).join(file).is_file() {
                found.push(format!("{name}/{file}"));
            }
        }
    }
    found.extend(named(root, ".overbridge/workspaces", ".settings.json")?);
    found.extend(named(root, ".overbridge/agent", ".zero-comments")?);
    found.sort();

    Ok(found)
}

/// What the `add` cases keep besides the state: the files a scaffold writes and their text.
fn scaffold_files(root: &std::path::Path) -> Res<String> {
    scaffold_names(root)?
        .iter()
        .map(|file| {
            Ok(format!(
                "--- file {file}\n{}",
                std::fs::read_to_string(root.join(file))?
            ))
        })
        .collect()
}

/// What the `up` cases keep after the state: the scaffolded file names, the tmux files they wrote and what the stub heard
/// (`tmux.log` is written here, from the words it was given).
fn up_files(name: &str, root: &std::path::Path, heard: &[String]) -> Res<String> {
    let mut text = String::from("--- scaffolded\n");

    for scaffolded in scaffold_names(root)? {
        text.push_str(&format!("{scaffolded}\n"));
    }
    let mut files: Vec<&str> = Vec::new();

    if ["up-", "upleader", "upinclude", "upoff", "upbadleader"]
        .iter()
        .any(|prefix| name.starts_with(prefix))
    {
        files.push(".overbridge/tmux.conf");
    }
    if name.starts_with("up-") || name.starts_with("upresume") || name.starts_with("upwidth") {
        files.push(".overbridge/layout.tmux");
    }
    files.extend([".overbridge/launch.log", "tmux.log", "gui.log"]);

    if !heard.is_empty() {
        std::fs::write(root.join("tmux.log"), format!("{}\n", heard.join("\n")))?;
    }

    for file in files {
        if let Ok(body) = std::fs::read_to_string(root.join(file)) {
            text.push_str(&format!("--- file {file}\n{body}"));
        }
    }

    Ok(text)
}

/// Words as a shell reads them for these cases: plain words and single-quoted ones.
fn words(line: &str) -> Vec<String> {
    let (mut found, mut current, mut quoted, mut any) = (Vec::new(), String::new(), false, false);

    for letter in line.chars() {
        match letter {
            '\'' => {
                quoted = !quoted;
                any = true;
            }
            ' ' if !quoted => {
                if any {
                    found.push(std::mem::take(&mut current));
                    any = false;
                }
            }
            other => {
                current.push(other);
                any = true;
            }
        }
    }
    if any {
        found.push(current);
    }

    found
}

#[test]
fn every_case_prints_and_writes_what_typescript_did() -> Res<()> {
    let cases = std::fs::read_to_string(golden_dir().join("cases.txt"))?;
    let mut ran = 0_u32;

    for line in cases
        .lines()
        .filter(|line| !line.starts_with('#') && !line.trim().is_empty())
    {
        let mut parts = line.splitn(3, '|').map(str::trim);
        let (name, bound, args) = (
            parts.next().ok_or("case name")?,
            parts.next().ok_or("bound workspace")?,
            parts.next().ok_or("arguments")?,
        );
        let variant = name.split('-').next().ok_or("case prefix")?;
        let world = world(variant)?;
        let is_tab = name.starts_with("newtab");
        let gone = Client::new(
            GoneTmux,
            Options {
                session: "ob-golden-none".to_owned(),
                in_session: true,
                ..Options::default()
            },
        )
        .with_pause(|_ms| {});
        let none = Client::new(NoTmux, Options::default());
        let root = world.root.to_str().ok_or("root is not UTF-8")?;
        let is_up = name.starts_with("up");
        let heard = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let stub = Client::new(
            StubTmux {
                alive: world.root.join("tmux.alive").exists(),
                heard: std::rc::Rc::clone(&heard),
            },
            Options {
                session: "ob-golden-none".to_owned(),
                in_session: name.starts_with("upinside"),
                conf: Some(format!("{root}/.overbridge/tmux.conf")),
                ..Options::default()
            },
        );
        let mux: &dyn ob_life::Session = if is_up {
            &stub
        } else if is_tab {
            &gone
        } else {
            &none
        };
        let package = package_dir().canonicalize()?;
        let package = package.to_str().ok_or("package is not UTF-8")?;
        let is_new = name.starts_with("new");
        let is_add = name.starts_with("add") || is_new;
        let is_checkout = name.starts_with("checkout");
        let is_cleanup = name.starts_with("cleanup");
        let home = format!("{root}/home");
        let cache = format!("{root}/cache");
        let agy_settings = format!("{root}/agy-settings.json");
        let path = format!("{root}/bin:{}", std::env::var("PATH").unwrap_or_default());
        let mut extra: Vec<(&str, &str)> = Vec::new();

        if is_add || is_checkout || is_up {
            extra.extend([
                ("HOME", home.as_str()),
                ("XDG_CACHE_HOME", cache.as_str()),
                ("OVERBRIDGE_HOOK_BIN", "/opt/ob-hook"),
                ("OVERBRIDGE_PACKAGE", package),
                ("OVERBRIDGE_AGY_SETTINGS", agy_settings.as_str()),
            ]);
        }

        if is_checkout || is_cleanup || is_up {
            extra.push(("PATH", path.as_str()));
        }
        let got = drive(
            &world,
            (bound != "-").then_some(bound),
            &words(args),
            mux,
            &extra,
        )?;
        let state = std::fs::read_to_string(world.root.join(".overbridge/state.json"))?;
        let files = if is_add {
            let scaffold = scaffold_files(&world.root)?;

            if is_new {
                format!("{scaffold}{}", trust_files(&world.root))
            } else {
                scaffold
            }
        } else if is_up {
            up_files(name, &world.root, &heard.borrow())?
        } else {
            String::new()
        };
        let text = redact(
            &format!(
                "exit {}\n{}\n{}--- state\n{state}{files}",
                got.code,
                got.err,
                if got.out.is_empty() {
                    String::new()
                } else {
                    format!("--- out\n{}\n", got.out)
                }
            ),
            root,
            package,
        )?;
        let want = std::fs::read_to_string(golden_dir().join(format!("{name}.txt")))?;

        assert_eq!(text.trim_end(), want.trim_end(), "case {name}");
        ran += 1;
    }

    assert!(ran >= 60, "ran {ran} cases");

    Ok(())
}
