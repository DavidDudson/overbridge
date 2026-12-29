//! Every case in `golden/cases.txt` over a fresh fixture root, compared with the output and `state.json` frozen beside it.

#[expect(dead_code, reason = "this binary runs every command with options")]
mod common;
#[expect(dead_code, reason = "this binary reads nothing typed into a session")]
mod fake_obd;
mod fake_top;

use std::fmt::Write as _;

use std::path::{Path, PathBuf};

use common::{Opts, Res, drive_with, golden_dir, world};
use fake_obd::FakeObd;
use fake_top::FakeTop;
use pretty_assertions::assert_eq;

/// The package folder the recordings ran from: the repository root.
fn package_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// `@ROOT@`, `@PKG@`, `<sha>` and `<at>` for what varies between runs, as `record.sh` writes them.
fn redact(text: &str, root: &str, package: &str) -> Res<String> {
    let rooted = text.replace(root, "@ROOT@").replace(package, "@PKG@");
    let launched =
        regex::Regex::new("pid=[0-9]+ ppid=[0-9]+")?.replace_all(&rooted, "pid=<pid> ppid=<ppid>");
    let shas = regex::Regex::new("[0-9a-f]{40}")?.replace_all(&launched, "<sha>");

    let stamps =
        regex::Regex::new("[0-9]{8}-[0-9]{4}-icebox")?.replace_all(&shas, "<stamp>-icebox");
    let named = regex::Regex::new("[0-9a-f]{7,12} left behind")?
        .replace_all(&stamps, "<short> left behind");
    let shorts = regex::Regex::new(r"\| [0-9a-f]{7} \|")?.replace_all(&named, "| <short> |");
    let ticked = regex::Regex::new(r#"\{"at":[0-9]{13},"#)?.replace_all(&shorts, r#"{"at":<ms>,"#);
    let dated =
        regex::Regex::new("20[0-9]{2}-[0-9]{2}-[0-9]{2}T[0-9:.]+Z")?.replace_all(&ticked, "<at>");

    let events =
        regex::Regex::new("\"message-[0-9]+-[0-9]+\"")?.replace_all(&dated, "\"message-<at>\"");

    Ok(regex::Regex::new("\"atMs\": [0-9]+")?
        .replace_all(&events, "\"atMs\": <at>")
        .into_owned())
}

/// What the `new` cases keep after the scaffold: the trust files, as `record.sh` lists them.
fn trust_files(root: &Path) -> String {
    std::iter::once("claude-config/.claude.json")
        .filter_map(|file| {
            std::fs::read_to_string(root.join(file))
                .ok()
                .map(|body| format!("--- file {file}\n{body}"))
        })
        .collect()
}

/// The names in `folder` of `root` that end in `suffix`, as `folder/name`.
fn named(root: &Path, folder: &str, suffix: &str) -> Res<Vec<String>> {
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
fn scaffold_names(root: &Path) -> Res<Vec<String>> {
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
    found.extend(named(root, ".overbridge/agent", ".approvals")?);
    found.sort();

    Ok(found)
}

/// What the `add` cases keep besides the state: the files a scaffold writes and their text.
fn scaffold_files(root: &Path) -> Res<String> {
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

/// Kept after the state by `up` cases: scaffolded file names, the launch log and the window stub's words.
fn up_files(root: &Path) -> Res<String> {
    let mut text = String::from("--- scaffolded\n");

    for scaffolded in scaffold_names(root)? {
        writeln!(text, "{scaffolded}")?;
    }

    for file in [".overbridge/launch.log", "gui.log"] {
        if let Ok(body) = std::fs::read_to_string(root.join(file)) {
            write!(text, "--- file {file}\n{body}")?;
        }
    }

    Ok(text)
}

/// Every path under `dir` as `find` prints it from `root`, apart from the bare clones, the cache and lock files.
fn listing(root: &Path, dir: &Path, found: &mut Vec<String>) -> Res<()> {
    for entry in std::fs::read_dir(dir)? {
        let path = entry?.path();
        let name = path
            .file_name()
            .map(|base| base.to_string_lossy().into_owned());
        let shown = format!("./{}", path.strip_prefix(root)?.display());

        if matches!(name.as_deref(), Some(".bare" | "cache" | "state.lock")) && dir == root
            || name.as_deref() == Some("state.lock")
        {
            continue;
        }
        found.push(shown);

        if path.is_dir() && !path.is_symlink() {
            listing(root, &path, found)?;
        }
    }

    Ok(())
}

/// What the `rm` cases keep after the state, as `record.sh` lists it: the files left, the trust files and the worktrees the clones register.
fn left_on_disk(root: &Path) -> Res<String> {
    let mut found = vec![".".to_owned()];
    listing(root, root, &mut found)?;
    found.sort();
    let mut parts = vec![
        format!("--- files\n{}\n", found.join("\n")),
        trust_files(root),
    ];

    for repo in ["app", "lib"] {
        let bare = root.join(".bare").join(format!("{repo}.git"));

        if !bare.is_dir() {
            continue;
        }
        let listed = std::process::Command::new("git")
            .arg("-C")
            .arg(&bare)
            .args(["worktree", "list", "--porcelain"])
            .output()?;
        let mut trees: Vec<String> = String::from_utf8(listed.stdout)?
            .lines()
            .filter(|line| line.starts_with("worktree "))
            .map(str::to_owned)
            .collect();
        trees.sort();
        parts.push(format!("--- worktrees {repo}\n{}\n", trees.join("\n")));
    }

    Ok(parts.concat())
}

/// Every file below `folder`, as paths relative to `root`.
fn walk(root: &Path, folder: &str, found: &mut Vec<String>) -> Res<()> {
    let Ok(entries) = std::fs::read_dir(root.join(folder)) else {
        return Ok(());
    };

    for entry in entries {
        let entry = entry?;
        let path = format!("{folder}/{}", entry.file_name().to_string_lossy());

        if entry.file_type()?.is_dir() {
            walk(root, &path, found)?;
        } else {
            found.push(path);
        }
    }

    Ok(())
}

/// Kept by `frz` cases, in `record.sh` order: each workspace's `.overbridge` files, the handoffs, the stop
/// log.
fn frozen_files(root: &Path) -> Res<String> {
    let mut found: Vec<String> = Vec::new();

    for name in named(root, "", "")? {
        let name = name.trim_start_matches('/').to_owned();

        if name.starts_with('w') {
            walk(root, &format!("{name}/.overbridge"), &mut found)?;
        }
    }
    found.sort();
    let mut shown: Vec<String> = Vec::new();
    let mut text = format!("--- files\n{}\n", found.join("\n"));

    shown.extend(
        std::iter::once("stop.log".to_owned()).chain(
            found
                .iter()
                .filter(|file| {
                    file.contains("/.overbridge/handoffs/")
                        && Path::new(file)
                            .extension()
                            .is_some_and(|ext| ext.eq_ignore_ascii_case("md"))
                })
                .cloned(),
        ),
    );
    shown.retain(|file| root.join(file).is_file());
    shown.sort();

    for file in shown {
        text.push_str("--- file ");
        text.push_str(&file);
        text.push('\n');
        text.push_str(&std::fs::read_to_string(root.join(&file))?);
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

/// Kept besides the state: the scaffold (add, new, thaw; new adds trust files), frozen files (frz), window
/// files (up).
fn case_files(name: &str, root: &Path) -> Res<String> {
    if name.starts_with("up") || name.starts_with("gui") {
        return up_files(root);
    }

    let is_new = name.starts_with("new") || name.starts_with("start");

    if name.starts_with("add") || is_new || name.starts_with("thawdrop") {
        let scaffold = scaffold_files(root)?;

        Ok(if is_new {
            format!("{scaffold}{}", trust_files(root))
        } else {
            scaffold
        })
    } else if name.starts_with("frz") {
        frozen_files(root)
    } else if name.starts_with("rm") {
        left_on_disk(root)
    } else {
        Ok(String::new())
    }
}

/// The `--- out` section of a command that printed on stdout; none when it printed nothing.
fn out_section(out: &str) -> String {
    if out.is_empty() {
        String::new()
    } else {
        format!("--- out\n{out}\n")
    }
}

/// The name, bound workspace and arguments of a `cases.txt` line.
fn split_case(line: &str) -> Res<(&str, &str, &str)> {
    let mut parts = line.splitn(3, '|').map(str::trim);

    Ok((
        parts.next().ok_or("case name")?,
        parts.next().ok_or("bound workspace")?,
        parts.next().ok_or("arguments")?,
    ))
}

/// The `cases.txt` line of the case named `name`.
fn case_line(name: &str) -> Res<String> {
    std::fs::read_to_string(golden_dir().join("cases.txt"))?
        .lines()
        .find(|line| {
            line.split('|')
                .next()
                .is_some_and(|first| first.trim() == name)
        })
        .map(str::to_owned)
        .ok_or_else(|| "no such case in cases.txt".into())
}

/// The agents a `start` case's server starts.
const STARTED: [&str; 10] = [
    "/agent/ensure/gh-app-5",
    "/agent/ensure/gh-app-7",
    "/agent/ensure/gh-app-5-stack",
    "/agent/ensure/gh-app-5-stack-2",
    "/agent/ensure/gh-app-7-stack",
    "/agent/ensure/pair",
    "/agent/ensure/spike",
    "/agent/ensure/w9",
    "/session/workspace/spike/reap",
    "/session/workspace/gh-app-5-stack/reap",
];

/// The case named `name`, run over a fresh fixture root and compared with its golden.
fn check_case(name: &str) -> Res<()> {
    let line = case_line(name)?;
    let (name, bound, args) = split_case(&line)?;
    let variant = name.split('-').next().ok_or("case prefix")?;
    let world = world(variant)?;
    let root = world.root.to_str().ok_or("root is not UTF-8")?;
    let is_up = name.starts_with("up") || name.starts_with("gui");
    let is_start = name.starts_with("start");
    let package = package_dir().canonicalize()?;
    let package = package.to_str().ok_or("package is not UTF-8")?;
    let wants_home = ["add", "new", "thawdrop", "checkout", "rm", "start"]
        .iter()
        .any(|prefix| name.starts_with(prefix));
    let wants_path = ["checkout", "cleanup", "rm", "start", "mdlchk"]
        .iter()
        .any(|prefix| name.starts_with(prefix));
    let home = format!("{root}/home");
    let cache = format!("{root}/cache");
    let host_path = std::env::var("PATH").unwrap_or_default();
    let host_path = if name.starts_with("guimissing") {
        // The case is "no ob-gui installed": a host with the real one on PATH would launch it.
        std::env::split_paths(&host_path)
            .filter(|dir| !dir.join("ob-gui").exists())
            .collect::<Vec<_>>()
    } else {
        std::env::split_paths(&host_path).collect()
    };
    let host_path = std::env::join_paths(host_path)?
        .to_string_lossy()
        .into_owned();
    let path = format!("{root}/bin:{host_path}");
    let mut extra: Vec<(&str, &str)> = Vec::new();

    if wants_home || is_up {
        extra.extend([
            ("HOME", home.as_str()),
            ("XDG_CACHE_HOME", cache.as_str()),
            ("OVERBRIDGE_HOOK_BIN", "/opt/ob-hook"),
            ("OVERBRIDGE_PACKAGE", package),
        ]);
    }

    if is_start {
        extra.push(("OVERBRIDGE_NO_AGENT_CHECK", "1"));
    }

    if name.ends_with("-for-the-user") {
        extra.push(("CLAUDECODE", "1"));
    }

    if wants_path || is_up || name.starts_with("frzblkgh") {
        extra.push(("PATH", path.as_str()));
    }

    // the claudecode cases run as an agent's shell does
    extra.extend(
        name.contains("-claudecode-")
            .then_some([("CLAUDECODE", "1"), ("OVERBRIDGE_NAME", bound)])
            .into_iter()
            .flatten(),
    );
    let top = name
        .starts_with("rm")
        .then(|| FakeTop::serving(world.root.join(".overbridge/top")))
        .transpose()?;
    // a `newtab` case's server knows no agent, so none starts
    let host = (is_start || name.starts_with("newtab"))
        .then(|| {
            let paths: &[&str] = if is_start { &STARTED } else { &[] };

            FakeObd::serving(paths)
        })
        .transpose()?;
    let bound = (bound != "-").then_some(bound);
    let opts = Opts {
        extra: &extra,
        obd: top
            .as_ref()
            .map(|served| &served.api)
            .or_else(|| host.as_ref().map(|served| &served.api)),
        ..Opts::default()
    };
    let got = drive_with(&world, bound, &words(args), opts)?;
    let state = std::fs::read_to_string(world.root.join(".overbridge/state.json"))?;
    let files = case_files(name, &world.root)?;
    let text = redact(
        &format!(
            "exit {}\n{}\n{}--- state\n{state}{files}",
            got.code,
            got.err,
            out_section(&got.out)
        ),
        root,
        package,
    )?;
    let want = std::fs::read_to_string(golden_dir().join(format!("{name}.txt")))?;

    assert_eq!(text.trim_end(), want.trim_end(), "case {name}");

    Ok(())
}

#[rstest::rstest]
#[case::gui("guirun", "gui", 1)]
#[case::up("upguirun", "up", 1)]
fn the_step_before_the_window_runs_only_when_one_opens(
    #[case] variant: &str,
    #[case] command: &str,
    #[case] runs: u32,
) -> Res<()> {
    let world = world(variant)?;
    let home = world.root.join("home").to_string_lossy().into_owned();
    let path = format!(
        "{}:{}",
        world.root.join("bin").display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let ran = std::cell::Cell::new(0_u32);
    let count = || ran.set(ran.get().saturating_add(1));

    drive_with(
        &world,
        None,
        &[command.to_owned()],
        Opts {
            extra: &[("HOME", &home), ("PATH", &path)],
            before_window: Some(&count),
            ..Opts::default()
        },
    )?;

    assert_eq!(ran.get(), runs);

    Ok(())
}

#[rstest::rstest]
fn every_case_prints_and_writes_what_the_golden_says(
    #[files("tests/golden/*.txt")]
    #[exclude("cases\\.txt$")]
    path: PathBuf,
) -> Res<()> {
    let name = path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .ok_or("case file name")?;

    check_case(name)
}

#[test]
fn every_case_has_a_golden_and_every_golden_a_case() -> Res<()> {
    let cases = std::fs::read_to_string(golden_dir().join("cases.txt"))?;
    let mut named: Vec<String> = cases
        .lines()
        .filter(|line| !line.starts_with('#') && !line.trim().is_empty())
        .map(|line| split_case(line).map(|(name, ..)| name.to_owned()))
        .collect::<Res<_>>()?;
    let mut files: Vec<String> = std::fs::read_dir(golden_dir())?
        .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
        .filter_map(|file| file.strip_suffix(".txt").map(str::to_owned))
        .filter(|stem| stem != "cases")
        .collect();
    named.sort();
    files.sort();

    assert_eq!(named, files);

    Ok(())
}
