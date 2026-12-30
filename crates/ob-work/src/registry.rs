//! `overbridge init` and `overbridge repo add`: the workspaces root and the repo registry (`repos.toml`).
//!
//! Every failure (a usage error, a bad or taken name, a registry that cannot be read, a failed git call) is
//! `overbridge: <message>` and exit 1.

use ob_fs::{LockPolicy, StateLock, SystemPace};
use std::io::Write as _;
use std::path::Path;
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
# [keys]
# leader = \"ctrl-space\"     # chord that presses a top panel button while Claude has focus: ctrl- or alt-, then space or a letter; \"off\" binds none
";

/// Why a step failed, as the message after `overbridge: `.
#[derive(Debug)]
pub(crate) struct Failed(pub(crate) String);

impl From<std::io::Error> for Failed {
    fn from(entry: std::io::Error) -> Self {
        Self(entry.to_string())
    }
}

/// A clone may take a while; every other git call here is local or one fetch.
const CLONE_LIMIT: Duration = Duration::from_secs(600);
const GIT_LIMIT: Duration = Duration::from_secs(120);

fn said_failure(io: &mut Io<'_>, why: &str) -> Exit {
    match writeln!(io.err, "overbridge: {why}") {
        Ok(()) | Err(_) => Exit::Code(1),
    }
}

/// Write the header into a missing `repos.toml`.
fn init_repos_file(path: &Path) -> std::io::Result<()> {
    if path.exists() {
        return Ok(());
    }
    std::fs::write(path, HEADER)
}

/// `overbridge init`: create the root, its `.bare` and meta folders and the registry file; print the root.
pub(crate) fn init(env: &Env, _args: &[&str], io: &mut Io<'_>) -> Exit {
    let made = [env.root.clone(), env.root.join(".bare"), env.meta()]
        .iter()
        .try_for_each(std::fs::create_dir_all)
        .and_then(|()| init_repos_file(&env.root.join("repos.toml")));

    if let Err(why) = made {
        return said_failure(io, &why.to_string());
    }
    let root = std::fs::canonicalize(&env.root).unwrap_or_else(|_| env.root.clone());

    match writeln!(io.out, "{}", root.display()) {
        Ok(()) => Exit::Code(0),
        Err(_) => Exit::Code(1),
    }
}

/// The arguments of `repo add <name> <url> [--branch b]`, or the usage or option error.
fn parse_add<'a>(args: &[&'a str]) -> Result<(&'a str, &'a str, Option<&'a str>), Failed> {
    let mut branch = None;
    let mut positionals = Vec::new();
    let mut it = args.iter().copied();

    while let Some(first) = it.next() {
        match first {
            "--branch" => {
                branch = Some(
                    it.next()
                        .filter(|second| !second.starts_with('-'))
                        .ok_or_else(|| {
                            Failed("Option '--branch <value>' argument missing".to_owned())
                        })?,
                );
            }
            flag if flag.starts_with("--branch=") => branch = flag.strip_prefix("--branch="),
            flag if flag.starts_with('-') && flag != "-" => {
                return Err(Failed(format!(
                    "Unknown option '{flag}'. To specify a positional argument starting with a '-', place it at the end of the command after '--', as in '-- \"{flag}\""
                )));
            }
            word => positionals.push(word),
        }
    }
    let [name, url] = positionals.as_slice() else {
        return Err(Failed(
            "usage: overbridge repo add <name> <url> [--branch b]".to_owned(),
        ));
    };

    Ok((name, url, branch))
}

/// Remote means `ssh://`, `https://`, `git://` or scp-style `user@host:path`. A local path, `file:` or transport helper (`ext::`) is not, so an
/// agent cannot clone a repo it may not read.
fn remote_url(url: &str) -> bool {
    if url.contains("::") || url.chars().any(char::is_whitespace) {
        return false;
    }
    if ["ssh://", "https://", "git://"]
        .iter()
        .any(|scheme| url.starts_with(scheme))
    {
        return true;
    }
    url.split_once(':').is_some_and(|(host, path)| {
        let (user, name) = host.split_once('@').unwrap_or(("", host));

        !path.is_empty()
            && !path.starts_with("//")
            && !name.eq_ignore_ascii_case("file")
            && !name.is_empty()
            && !name.contains('/')
            && !user.contains('/')
            && !user.starts_with('-')
            && !name.starts_with('-')
    })
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|second| second.is_ascii_alphanumeric() || second == b'_' || second == b'-')
}

/// Whether `name` is free in the registry text; None for an unusable registry.
fn name_is_free(text: &str, name: &str) -> Option<bool> {
    let data: toml::Table = toml::from_str(text).ok()?;
    let Some(toml::Value::Table(repos)) = data.get("repos") else {
        return Some(true);
    };

    for spec in repos.values() {
        spec.as_table()?
            .get("url")?
            .as_str()
            .filter(|unit| !unit.is_empty())?;
    }

    Some(!repos.contains_key(name))
}

/// Why a `repos.toml` cannot be used: the parse error, else the first repo with no url.
fn unreadable_registry(text: &str) -> String {
    let data: toml::Table = match toml::from_str(text) {
        Ok(data) => data,
        Err(why) => return format!("repos.toml: {}", why.message()),
    };
    let bad = data
        .get("repos")
        .and_then(toml::Value::as_table)
        .and_then(|repos| {
            repos
                .iter()
                .find(|(_, spec)| {
                    spec.get("url")
                        .and_then(toml::Value::as_str)
                        .is_none_or(str::is_empty)
                })
                .map(|(name, _)| name.clone())
        });

    bad.map_or_else(
        || "repos.toml: unreadable".to_owned(),
        |name| format!("repos.toml: repos.{name} has no url"),
    )
}

/// `git <args>` inside `limit`: trimmed stdout, or the text of the failure.
pub(crate) fn git(args: &[&str], limit: Duration) -> Result<String, Failed> {
    let words = args.join(" ");
    let fail = |why: &str| Failed(format!("`git {words}` failed:\n{why}"));
    let out = ob_git::run_git(None, args, limit).map_err(|entry| fail(&entry.to_string()))?;
    let (stdout, stderr) = (&out.stdout, &out.stderr);

    if out.ok {
        Ok(stdout.trim().to_owned())
    } else {
        Err(fail(if stderr.trim().is_empty() {
            stdout.trim()
        } else {
            stderr.trim()
        }))
    }
}

/// The repo's default branch: the one named, else the bare clone's HEAD.
pub(crate) fn default_branch(bare: &Path, named: Option<&str>) -> Result<String, Failed> {
    named.map_or_else(
        || {
            git(
                &[
                    "-C",
                    &bare.display().to_string(),
                    "symbolic-ref",
                    "--short",
                    "HEAD",
                ],
                GIT_LIMIT,
            )
        },
        |second| Ok(second.to_owned()),
    )
}

/// Clone `url` as a bare repo with a normal remote-tracking refspec; a no-op when it is there.
pub(crate) fn ensure_bare(
    bare: &Path,
    url: &str,
    named: Option<&str>,
    err: &mut dyn std::io::Write,
) -> Result<(), Failed> {
    if bare.exists() {
        return Ok(());
    }
    let second = bare.display().to_string();

    if let Some(dir) = bare.parent() {
        std::fs::create_dir_all(dir)?;
    }
    writeln!(err, "cloning {url} → {second}")?;
    git(&["clone", "--bare", url, &second], CLONE_LIMIT)?;
    git(
        &[
            "-C",
            &second,
            "config",
            "remote.origin.fetch",
            "+refs/heads/*:refs/remotes/origin/*",
        ],
        GIT_LIMIT,
    )?;
    git(
        &["-C", &second, "fetch", "origin", "--prune", "--quiet"],
        CLONE_LIMIT,
    )?;
    let def = default_branch(bare, named)?;
    let heads = git(
        &[
            "-C",
            &second,
            "for-each-ref",
            "--format=%(refname:short)",
            "refs/heads",
        ],
        GIT_LIMIT,
    )?;

    for head in heads
        .lines()
        .filter(|handle| !handle.is_empty() && *handle != def)
    {
        git(&["-C", &second, "branch", "-D", head], GIT_LIMIT)?;
    }

    Ok(())
}

/// The block appended to `repos.toml` (JSON strings are valid TOML basic strings).
fn repo_block(name: &str, url: &str, branch: Option<&str>) -> String {
    let quote = |state: &str| serde_json::to_string(state).unwrap_or_default();
    let mut block = format!("\n[repos.{name}]\nurl = {}\n", quote(url));

    if let Some(second) = branch.filter(|second| !second.is_empty()) {
        block = format!("{block}default_branch = {}\n", quote(second));
    }

    block
}

/// Refuses a clone left by a dropped repo whose origin is not `url`. The message leaves out the old url.
fn same_origin(bare: &Path, url: &str) -> Result<(), Failed> {
    if !bare.exists() {
        return Ok(());
    }
    let path = bare.display().to_string();
    let origin = git(
        &["-C", &path, "config", "--get", "remote.origin.url"],
        GIT_LIMIT,
    )?;
    let plain = |url: &str| {
        url.trim_end_matches('/')
            .trim_end_matches(".git")
            .to_owned()
    };

    if plain(&origin) == plain(url) {
        Ok(())
    } else {
        Err(Failed(format!(
            "{path} holds a clone of another url: delete that folder, then add the repo again"
        )))
    }
}

fn register(file: &Path, block: &str) -> Result<(), Failed> {
    let _lock = StateLock::acquire(
        &file.with_extension("toml.lock"),
        LockPolicy::default(),
        &SystemPace,
    )
    .map_err(|why| Failed(why.to_string()))?;
    init_repos_file(file)?;
    let mut func = std::fs::OpenOptions::new().append(true).open(file)?;

    func.write_all(block.as_bytes())?;

    Ok(())
}

/// `overbridge repo add <name> <url> [--branch b]`: clone the repo bare and register it.
pub(crate) fn repo_add(env: &Env, args: &[&str], io: &mut Io<'_>) -> Exit {
    let (name, url, branch) = match parse_add(args) {
        Ok(parsed) => parsed,
        Err(Failed(why)) => return said_failure(io, &why),
    };

    if !valid_name(name) {
        return said_failure(
            io,
            &format!("invalid repo name '{name}' (letters, digits, - and _)"),
        );
    }
    // a caller bound to a workspace or standing in one is an agent's shell
    if (env.name.is_some() || env.cwd.starts_with(&env.root)) && !remote_url(url) {
        return said_failure(
            io,
            "a workspace can register only a remote url (ssh://, https://, git:// or user@host:path)",
        );
    }
    let file = env.root.join("repos.toml");
    let text = match std::fs::read_to_string(&file) {
        Ok(ticket) => ticket,
        Err(entry) if entry.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(entry) => return said_failure(io, &entry.to_string()),
    };

    match name_is_free(&text, name) {
        Some(true) => {}
        Some(false) => return said_failure(io, &format!("repo '{name}' already registered")),
        None => return said_failure(io, &unreadable_registry(&text)),
    }
    let bare = env.root.join(".bare").join(format!("{name}.git"));
    let added = same_origin(&bare, url)
        .and_then(|()| ensure_bare(&bare, url, branch, io.err))
        .and_then(|()| register(&file, &repo_block(name, url, branch)))
        .and_then(|()| default_branch(&bare, branch));
    let said = match &added {
        Ok(def) => writeln!(io.err, "registered {name} (default branch {def})"),
        Err(Failed(why)) => writeln!(io.err, "overbridge: {why}"),
    };

    match (added, said) {
        (Ok(_), Ok(())) => Exit::Code(0),
        _ => Exit::Code(1),
    }
}

#[cfg(test)]
mod tests {
    use super::{GIT_LIMIT, git, remote_url, same_origin};

    #[test]
    fn a_left_over_clone_is_reused_only_for_its_own_url() {
        let dir = tempfile::tempdir().expect("tempdir");
        let bare = dir.path().join("web.git");
        let path = bare.display().to_string();
        git(&["init", "--bare", "-q", &path], GIT_LIMIT).expect("init");
        let url = "https://github.com/o/web.git";
        git(
            &["-C", &path, "config", "remote.origin.url", url],
            GIT_LIMIT,
        )
        .expect("origin");

        same_origin(&bare, "https://github.com/o/web").expect("same repo");
        same_origin(&bare, "https://github.com/other/web").expect_err("another repo");
    }

    #[test]
    fn remote_url_takes_remotes_only() {
        for (url, remote) in [
            ("git@github.com:o/r.git", true),
            ("ssh://git@host/o/r.git", true),
            ("https://github.com/o/r", true),
            ("git://host/o/r", true),
            ("/home/u/workspaces/ws2/app", false),
            ("./app", false),
            ("../app", false),
            ("~/app", false),
            ("app", false),
            ("file:///home/u/app", false),
            ("ext::sh -c id", false),
            ("fd::3", false),
            ("-oProxyCommand=x:y", false),
            ("a/b@c:d", false),
        ] {
            assert_eq!(remote_url(url), remote, "{url}");
        }
    }
}
