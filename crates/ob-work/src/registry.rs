//! `overbridge init` and `overbridge repo add`: the workspaces root and the repo registry (`repos.toml`).
//!
//! Anything TypeScript words before a change is made (a usage error, a bad or taken name, a registry it cannot read) is
//! `Exit::Fallback`. A git call that fails after the clone began is worded here, in TypeScript's shape.

use std::io::{Read, Write as _};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use ob_cli::Env;

use crate::{Exit, Io};

/// The comment block `init` writes at the top of a new `repos.toml`.
const HEADER: &str = "# overbridge repo registry. Add with `overbridge repo add <name> <url>`.
#
# [repos.example]
# url = \"git@github.com:you/example.git\"
# default_branch = \"main\"   # optional, defaults to the remote HEAD
#
# [sidebar]
# width = 60                # columns of the tab sidebar, 12 to 200
# motion = \"while-active\"   # \"while-active\" animates the busy glyph, \"off\" keeps it still
# layout = \"auto\"           # auto (compact when narrow), compact or wide
#
# [keys]
# leader = \"ctrl-space\"     # chord that presses a top panel button while Claude has focus: ctrl- or alt-, then space or a letter; \"off\" binds none
";

/// A clone may take a while; every other git call here is local or one fetch.
const CLONE_LIMIT: Duration = Duration::from_secs(600);
const GIT_LIMIT: Duration = Duration::from_secs(120);

/// Whether the pre-rename `.ws` meta folder is waiting for TypeScript to rename it.
fn legacy_meta(env: &Env) -> bool {
    !env.meta().exists() && env.root.join(".ws").exists()
}

/// Write the header into a missing `repos.toml`.
fn init_repos_file(path: &Path) -> std::io::Result<()> {
    if path.exists() {
        return Ok(());
    }
    std::fs::write(path, HEADER)
}

/// `overbridge init`: create the root, its `.bare` and meta folders and the registry file; print the root.
pub fn init(env: &Env, args: &[&str], io: &mut Io<'_>) -> Exit {
    if !args.is_empty() || legacy_meta(env) {
        return Exit::Fallback;
    }
    let made = [env.root.clone(), env.root.join(".bare"), env.meta()]
        .iter()
        .try_for_each(std::fs::create_dir_all)
        .and_then(|()| init_repos_file(&env.root.join("repos.toml")));

    if made.is_err() {
        return Exit::Fallback;
    }
    let root = std::fs::canonicalize(&env.root).unwrap_or_else(|_| env.root.clone());

    match writeln!(io.out, "{}", root.display()) {
        Ok(()) => Exit::Code(0),
        Err(_) => Exit::Code(1),
    }
}

/// The arguments of `repo add <name> <url> [--branch b]`, or None when TypeScript words the error.
fn parse_add<'a>(args: &[&'a str]) -> Option<(&'a str, &'a str, Option<&'a str>)> {
    let mut branch = None;
    let mut positionals = Vec::new();
    let mut it = args.iter().copied();

    while let Some(a) = it.next() {
        match a {
            "--branch" => branch = Some(it.next().filter(|b| !b.starts_with('-'))?),
            flag if flag.starts_with('-') => return None,
            word => positionals.push(word),
        }
    }
    let [name, url] = positionals.as_slice() else {
        return None;
    };

    Some((name, url, branch))
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// Whether `name` is free in the registry text; None for a registry TypeScript must judge.
fn name_is_free(text: &str, name: &str) -> Option<bool> {
    let data: toml::Table = toml::from_str(text).ok()?;
    let Some(toml::Value::Table(repos)) = data.get("repos") else {
        return Some(true);
    };

    for spec in repos.values() {
        spec.as_table()?
            .get("url")?
            .as_str()
            .filter(|u| !u.is_empty())?;
    }

    Some(!repos.contains_key(name))
}

fn drain<R: Read + Send + 'static>(pipe: Option<R>) -> std::thread::JoinHandle<String> {
    std::thread::spawn(move || {
        let mut buf = String::new();

        if let Some(mut p) = pipe {
            match p.read_to_string(&mut buf) {
                Ok(_) | Err(_) => {}
            }
        }
        buf
    })
}

/// `git <args>` inside `limit`: trimmed stdout, or the text of the failure.
fn git(args: &[&str], limit: Duration) -> Result<String, String> {
    let words = args.join(" ");
    let fail = |why: &str| format!("`git {words}` failed:\n{why}");
    let mut child = Command::new("git")
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| fail(&e.to_string()))?;
    let out = drain(child.stdout.take());
    let err = drain(child.stderr.take());
    let status = ob_spawn::wait_within(&mut child, limit);
    let out = out.join().unwrap_or_default();
    let err = err.join().unwrap_or_default();

    match status {
        Some(s) if s.success() => Ok(out.trim().to_owned()),
        Some(_) => Err(fail(if err.trim().is_empty() {
            out.trim()
        } else {
            err.trim()
        })),
        None => Err(fail("timed out")),
    }
}

/// The repo's default branch: the one named, else the bare clone's HEAD.
fn default_branch(bare: &Path, named: Option<&str>) -> Result<String, String> {
    match named {
        Some(b) => Ok(b.to_owned()),
        None => git(
            &[
                "-C",
                &bare.display().to_string(),
                "symbolic-ref",
                "--short",
                "HEAD",
            ],
            GIT_LIMIT,
        ),
    }
}

/// Clone `url` as a bare repo with a normal remote-tracking refspec; a no-op when it is there.
fn ensure_bare(
    bare: &Path,
    url: &str,
    named: Option<&str>,
    err: &mut dyn std::io::Write,
) -> Result<(), String> {
    if bare.exists() {
        return Ok(());
    }
    let b = bare.display().to_string();

    if let Some(dir) = bare.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    writeln!(err, "cloning {url} → {b}").map_err(|e| e.to_string())?;
    git(&["clone", "--bare", url, &b], CLONE_LIMIT)?;
    git(
        &[
            "-C",
            &b,
            "config",
            "remote.origin.fetch",
            "+refs/heads/*:refs/remotes/origin/*",
        ],
        GIT_LIMIT,
    )?;
    git(
        &["-C", &b, "fetch", "origin", "--prune", "--quiet"],
        CLONE_LIMIT,
    )?;
    let def = default_branch(bare, named)?;
    let heads = git(
        &[
            "-C",
            &b,
            "for-each-ref",
            "--format=%(refname:short)",
            "refs/heads",
        ],
        GIT_LIMIT,
    )?;

    for head in heads.lines().filter(|h| !h.is_empty() && *h != def) {
        git(&["-C", &b, "branch", "-D", head], GIT_LIMIT)?;
    }

    Ok(())
}

/// The block TypeScript appends to `repos.toml` (JSON strings are valid TOML basic strings).
fn repo_block(name: &str, url: &str, branch: Option<&str>) -> String {
    let quote = |s: &str| serde_json::to_string(s).unwrap_or_default();
    let mut block = format!("\n[repos.{name}]\nurl = {}\n", quote(url));

    if let Some(b) = branch.filter(|b| !b.is_empty()) {
        block.push_str(&format!("default_branch = {}\n", quote(b)));
    }

    block
}

fn register(file: &Path, block: &str) -> Result<(), String> {
    init_repos_file(file).map_err(|e| e.to_string())?;
    let mut f = std::fs::OpenOptions::new()
        .append(true)
        .open(file)
        .map_err(|e| e.to_string())?;

    f.write_all(block.as_bytes()).map_err(|e| e.to_string())
}

/// `overbridge repo add <name> <url> [--branch b]`: clone the repo bare and register it.
pub fn repo_add(env: &Env, args: &[&str], io: &mut Io<'_>) -> Exit {
    let Some((name, url, branch)) = parse_add(args) else {
        return Exit::Fallback;
    };
    let file = env.root.join("repos.toml");
    let text = match std::fs::read_to_string(&file) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(_) => return Exit::Fallback,
    };

    if !valid_name(name)
        || url.is_empty()
        || name_is_free(&text, name) != Some(true)
        || legacy_meta(env)
    {
        return Exit::Fallback;
    }
    let bare = env.root.join(".bare").join(format!("{name}.git"));
    let added = ensure_bare(&bare, url, branch, io.err)
        .and_then(|()| register(&file, &repo_block(name, url, branch)))
        .and_then(|()| default_branch(&bare, branch));
    let said = match &added {
        Ok(def) => writeln!(io.err, "registered {name} (default branch {def})"),
        Err(why) => writeln!(io.err, "overbridge: {why}"),
    };

    match (added, said) {
        (Ok(_), Ok(())) => Exit::Code(0),
        _ => Exit::Code(1),
    }
}
