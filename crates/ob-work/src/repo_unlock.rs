//! `overbridge repo unlock`: clear a stale `index.lock` in the git dir of the worktree this workspace claims.
//!
//! The one file it can remove is `index.lock` in that git dir: it takes no path, the file must be at least a minute old and no
//! git process may be using the worktree. Every run, allowed or refused, is an audit record in the workspace's history.

use std::os::unix::fs::MetadataExt as _;
use std::path::{Component, Path, PathBuf};

use ob_cli::Env;
use ob_proc::ProcFs;
use ob_proc::ProcInfo;
use ob_proc::tree::{ancestry, by_pid_of};
use serde_json::json;

use crate::registry::Failed;
use crate::{Exit, Io};

const LOCK_NAME: &str = "index.lock";
/// A lock younger than this may belong to a git that is still starting.
const LOCK_MIN_AGE_MS: i128 = 60_000;
const GIT_ENV_NAMES: [&str; 4] = [
    "GIT_DIR",
    "GIT_INDEX_FILE",
    "GIT_WORK_TREE",
    "GIT_COMMON_DIR",
];
const GIT_PATH_OPTIONS: [&str; 3] = ["-C", "--git-dir", "--work-tree"];
const COMMAND_PREVIEW_CHARS: usize = 60;
/// A history file is cut to its newest half once it passes this size.
const MAX_HISTORY_BYTES: u64 = 4 * 1024 * 1024;

/// `path.resolve`: `part` against `base`, normalised without touching the disk.
fn resolve(base: &Path, part: &Path) -> PathBuf {
    let mut out = PathBuf::new();

    for component in base.join(part).components() {
        match component {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other),
        }
    }

    out
}

/// `realPath`: the longest existing prefix resolved, the rest appended; None for a dangling symlink.
fn real_path(path: &Path) -> Option<PathBuf> {
    let mut tail: Vec<std::ffi::OsString> = Vec::new();
    let mut current = path.to_path_buf();

    loop {
        if let Ok(real) = std::fs::canonicalize(&current) {
            return Some(tail.iter().rev().fold(real, |acc, part| acc.join(part)));
        }
        if std::fs::symlink_metadata(&current).is_ok_and(|meta| meta.is_symlink()) {
            return None;
        }
        tail.push(current.file_name()?.to_owned());
        current = current.parent()?.to_path_buf();
    }
}

/// What `unlock_refusal` judges.
#[derive(Debug)]
struct LockFacts<'facts> {
    gitdir: &'facts Path,
    worktree: &'facts Path,
    /// (is a regular file, mtime in ms); None when there is no lock.
    lock: Option<(bool, i128)>,
    now_ms: i128,
    /// None when the process list could not be read.
    procs: Option<&'facts [ProcInfo]>,
}

fn is_git(proc: &ProcInfo) -> bool {
    let first = proc.command.split(' ').next().unwrap_or_default();

    proc.comm == "git"
        || proc.comm.starts_with("git-")
        || Path::new(first).file_name().and_then(|name| name.to_str()) == Some("git")
}

/// The paths a git process was pointed at: its GIT_* variables and its `-C`, `--git-dir` and `--work-tree` arguments.
fn named_paths(proc: &ProcInfo) -> Vec<String> {
    let mut named: Vec<String> = GIT_ENV_NAMES
        .iter()
        .filter_map(|name| proc.env.get(*name))
        .filter(|value| !value.is_empty())
        .cloned()
        .collect();
    let words: Vec<&str> = proc.command.split(' ').collect();

    for (index, word) in words.iter().enumerate() {
        let joined = GIT_PATH_OPTIONS
            .iter()
            .find(|option| **option != "-C" && word.starts_with(&format!("{option}=")));

        if let Some(option) = joined {
            named.push(word.chars().skip(option.chars().count() + 1).collect());
        } else if GIT_PATH_OPTIONS.contains(word)
            && let Some(next) = words.get(index + 1).filter(|next| !next.is_empty())
        {
            named.push((*next).to_owned());
        }
    }

    named
}

fn in_scope(path: &Path, gitdir: &Path, worktree: &Path) -> bool {
    let inside =
        |candidate: &Path| candidate.starts_with(gitdir) || candidate.starts_with(worktree);

    inside(&resolve(Path::new("/"), path)) || real_path(path).is_some_and(|real| inside(&real))
}

/// The processes that may hold the lock; fails closed on a git whose cwd is unknown.
fn holders_of<'procs>(
    procs: &'procs [ProcInfo],
    gitdir: &Path,
    worktree: &Path,
) -> Vec<&'procs ProcInfo> {
    procs
        .iter()
        .filter(|proc| {
            for named in named_paths(proc) {
                let path = Path::new(&named);

                if path.is_absolute() {
                    if in_scope(path, gitdir, worktree) {
                        return true;
                    }
                } else if let Some(cwd) = &proc.cwd {
                    if in_scope(&resolve(Path::new(cwd), path), gitdir, worktree) {
                        return true;
                    }
                } else {
                    return true;
                }
            }

            is_git(proc)
                && match &proc.cwd {
                    None => true,
                    Some(cwd) => {
                        in_scope(Path::new(cwd), gitdir, worktree)
                            || proc.command.contains(&gitdir.display().to_string())
                            || proc.command.contains(&worktree.display().to_string())
                    }
                }
        })
        .collect()
}

/// Why the lock may not be removed, or None when it may. Pure.
fn unlock_refusal(facts: &LockFacts<'_>) -> Option<String> {
    let place = facts.gitdir.join(LOCK_NAME).display().to_string();
    let Some((regular, mtime_ms)) = facts.lock else {
        return Some(format!("there is no {place}; nothing to clear"));
    };

    if !regular {
        return Some(format!("{place} is not a plain file; clear it by hand"));
    }
    let age = facts.now_ms - mtime_ms;

    if age < LOCK_MIN_AGE_MS {
        return Some(format!(
            "{place} is only {}s old; a git may still be running. Wait until it is 60s old",
            ((age + 500).div_euclid(1000)).max(0)
        ));
    }
    let Some(procs) = facts.procs else {
        return Some(
            "could not read the process list, so cannot tell whether git is running; nothing was removed"
                .to_owned(),
        );
    };
    let holders = holders_of(procs, facts.gitdir, facts.worktree);

    if holders.is_empty() {
        return None;
    }
    let shown: Vec<String> = holders
        .iter()
        .map(|proc| {
            let head: String = proc.command.chars().take(COMMAND_PREVIEW_CHARS).collect();

            format!("pid {} {head}", proc.pid)
        })
        .collect();

    Some(format!(
        "git is running in this worktree ({}); wait for it",
        shown.join("; ")
    ))
}

/// The git dir of the linked worktree at `worktree`, from its `.git` file, verified both ways. Never runs git.
fn worktree_gitdir(bare: &Path, worktree: &Path) -> Result<PathBuf, Failed> {
    let dotgit = worktree.join(".git");

    if !std::fs::symlink_metadata(&dotgit).is_ok_and(|meta| meta.is_file()) {
        return Err(Failed(format!(
            "{} is not a linked worktree",
            worktree.display()
        )));
    }
    let text = std::fs::read_to_string(&dotgit).unwrap_or_default();
    let named = text
        .lines()
        .find_map(|line| line.strip_prefix("gitdir:"))
        .map(str::trim)
        .filter(|rest| !rest.is_empty());
    let gitdir = named.and_then(|rest| real_path(&resolve(worktree, Path::new(rest))));
    let real_bare = real_path(bare);
    let pointed = match (&gitdir, &real_bare) {
        (Some(dir), Some(real)) if dir.parent() == Some(&real.join("worktrees")) => dir.clone(),
        _ => {
            return Err(Failed(format!(
                "{}/.git does not point into {}/worktrees; refusing",
                worktree.display(),
                bare.display()
            )));
        }
    };
    let back = std::fs::read_to_string(pointed.join("gitdir"))
        .map_or_else(|_| String::new(), |text| text.trim().to_owned());
    let back_real = (!back.is_empty())
        .then(|| real_path(&resolve(&pointed, Path::new(&back))))
        .flatten();

    if back_real.is_none() || back_real != real_path(&dotgit) {
        return Err(Failed(format!(
            "{} does not belong to {}; refusing",
            pointed.display(),
            worktree.display()
        )));
    }

    Ok(pointed)
}

/// What an audited command writes to the workspace's history. Never fails the command: a record that could not be written is said on stderr.
struct Audit<'audit> {
    history: PathBuf,
    ws: &'audit str,
    now_ms: u64,
}

impl Audit<'_> {
    fn record(&self, target: &str, ok: bool, detail: Option<&str>, err: &mut dyn std::io::Write) {
        let mut line = json!({"kind": "audit", "at": self.now_ms, "action": "repo-unlock", "target": target, "ok": ok});

        if let (Some(text), Some(map)) = (detail, line.as_object_mut()) {
            map.insert("detail".to_owned(), json!(text));
        }
        let file = self.history.join(format!("{}.jsonl", safe_name(self.ws)));
        let written = std::fs::DirBuilder::new()
            .recursive(true)
            .mode_700()
            .create(&self.history)
            .map_err(|source| source.to_string())
            .and_then(|()| ob_fs::append(&file, &[line]).map_err(|source| source.to_string()))
            .and_then(|()| cut_to_newest_half(&file).map_err(|source| source.to_string()));

        if let Err(why) = written {
            drop(writeln!(err, "warning: audit record not written: {why}"));
        }
    }
}

trait Mode700 {
    fn mode_700(&mut self) -> &mut Self;
}

impl Mode700 for std::fs::DirBuilder {
    fn mode_700(&mut self) -> &mut Self {
        std::os::unix::fs::DirBuilderExt::mode(self, 0o700)
    }
}

fn safe_name(ws: &str) -> String {
    ws.chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || matches!(ch, '_' | '@' | '.' | '-') {
                ch
            } else {
                '_'
            }
        })
        .collect()
}

fn cut_to_newest_half(file: &Path) -> std::io::Result<()> {
    if std::fs::metadata(file)?.len() <= MAX_HISTORY_BYTES {
        return Ok(());
    }
    let text = std::fs::read_to_string(file)?;
    let lines: Vec<&str> = text.lines().filter(|line| !line.is_empty()).collect();
    let kept = lines.get(lines.len() / 2..).unwrap_or_default();

    std::fs::write(file, format!("{}\n", kept.join("\n")))
}

fn fail(io: &mut Io<'_>, why: &str) -> Exit {
    drop(writeln!(io.err, "overbridge: {why}"));
    Exit::Code(1)
}

/// Whether this process runs under an agent: `CLAUDECODE` is set or an ancestor is `claude`.
fn is_agent() -> bool {
    if std::env::var("CLAUDECODE").is_ok_and(|value| !value.is_empty()) {
        return true;
    }
    let Some(procs) = ProcFs::system().and_then(|fs| fs.list_proc_info(&[], false)) else {
        return false;
    };
    let by_pid = by_pid_of(&procs);

    ancestry(&by_pid, std::process::id())
        .iter()
        .any(|proc| proc.comm == "claude")
}

/// The workspace under `root` that `dir` is in, unless hidden.
fn workspace_in(root: &Path, dir: &Path) -> Option<String> {
    let rel = resolve(Path::new("/"), dir)
        .strip_prefix(root)
        .ok()?
        .to_path_buf();
    let first = rel.components().next()?.as_os_str().to_str()?.to_owned();

    (!first.starts_with('.')).then_some(first)
}

/// The repos `ws` claims, in state order, or the reason there is no such workspace.
fn repos_of(env: &Env, ws: &str) -> Result<Vec<String>, Failed> {
    let text = std::fs::read_to_string(env.meta().join("state.json")).unwrap_or_default();
    let state: serde_json::Value = if text.is_empty() {
        json!({"version": 1, "workspaces": {}})
    } else {
        serde_json::from_str(&text).map_err(|source| Failed(source.to_string()))?
    };
    let record = state
        .get("workspaces")
        .and_then(|all| all.get(ws))
        .ok_or_else(|| Failed(format!("no workspace '{ws}'")))?;

    Ok(record
        .get("repos")
        .and_then(serde_json::Value::as_object)
        .map_or_default(|repos| repos.keys().cloned().collect()))
}

/// The positional words of `repo unlock`, or the option or usage error TypeScript prints.
fn positionals_of<'a>(args: &[&'a str]) -> Result<Vec<&'a str>, String> {
    let mut positionals = Vec::new();
    let mut literal = false;

    for arg in args {
        if literal || !arg.starts_with('-') || *arg == "-" {
            positionals.push(*arg);
        } else if *arg == "--" {
            literal = true;
        } else {
            return Err(format!(
                "Unknown option '{arg}'. To specify a positional argument starting with a '-', place it at the end of the command after '--', as in '-- \"{arg}\""
            ));
        }
    }
    if positionals.len() > 1 {
        return Err("usage: overbridge repo unlock [repo]".to_owned());
    }

    Ok(positionals)
}

/// The repo to unlock: the one named, else the workspace's only one.
fn choose_repo(repos: &[String], named: Option<&str>, ws: &str) -> Result<String, String> {
    match named {
        Some(name) if repos.iter().any(|have| have == name) => Ok(name.to_owned()),
        Some(name) => Err(format!("{name} is not a repo of {ws}")),
        None => {
            let [only] = repos else {
                let listed = if repos.is_empty() {
                    "this workspace has none".to_owned()
                } else {
                    repos.join(", ")
                };

                return Err(format!(
                    "name the repo: overbridge repo unlock <repo> ({listed})"
                ));
            };

            Ok(only.clone())
        }
    }
}

fn list_procs() -> Option<Vec<ProcInfo>> {
    ProcFs::system().and_then(|fs| fs.list_proc_info(&GIT_ENV_NAMES, true))
}

/// Check the lock is still the file that was judged and no git has started since, then unlink it.
fn remove_if_unchanged(
    lock: &Path,
    seen: Option<&std::fs::Metadata>,
    gitdir: &Path,
    tree: &Path,
) -> Result<(), String> {
    let again = std::fs::symlink_metadata(lock).ok();
    let same = matches!((seen, &again), (Some(before), Some(after))
        if after.is_file() && after.ino() == before.ino() && (after.mtime(), after.mtime_nsec()) == (before.mtime(), before.mtime_nsec()));

    if !same {
        return Err(format!(
            "{} changed while it was checked; nothing was removed",
            lock.display()
        ));
    }
    if list_procs().is_none_or(|list| !holders_of(&list, gitdir, tree).is_empty()) {
        return Err(
            "git started in this worktree while the lock was checked; nothing was removed"
                .to_owned(),
        );
    }
    std::fs::remove_file(lock).map_err(|why| format!("could not remove {}: {why}", lock.display()))
}

/// `overbridge repo unlock [repo]`.
pub(crate) fn run(env: &Env, args: &[&str], io: &mut Io<'_>) -> Exit {
    let positionals = match positionals_of(args) {
        Ok(found) => found,
        Err(why) => return fail(io, &why),
    };
    let Some(ws) = env.name.as_deref() else {
        return fail(
            io,
            "not inside a workspace; cd into one or pass --ws <name>",
        );
    };
    let repos = match repos_of(env, ws) {
        Ok(repos) => repos,
        Err(Failed(why)) => return fail(io, &why),
    };
    let here = workspace_in(&env.root, &env.cwd);

    if let Some(other) = here.as_deref().filter(|here| *here != ws) {
        return fail(
            io,
            &format!("this shell is in workspace {other} but is bound to {ws}; run it from {ws}"),
        );
    }
    if here.is_none() && is_agent() && !env.cwd.starts_with(env.meta().join("tmp").join(ws)) {
        return fail(
            io,
            &format!("run this from {ws}'s own folder: this shell is outside every workspace"),
        );
    }
    let repo = match choose_repo(&repos, positionals.first().copied(), ws) {
        Ok(found) => found,
        Err(why) => return fail(io, &why),
    };
    let audit = Audit {
        history: env.meta().join("history"),
        ws,
        now_ms: io.now_ms,
    };
    let target = format!("{repo}/{LOCK_NAME}");
    let refuse = |io: &mut Io<'_>, why: &str| {
        audit.record(&target, false, Some(why), io.err);
        fail(io, why)
    };
    let worktree = env.root.join(ws).join(&repo);
    let (tree, home) = (real_path(&worktree), real_path(&env.root.join(ws)));
    let Some((tree, _)) = tree.zip(home).filter(|(tree, home)| tree.starts_with(home)) else {
        return refuse(
            io,
            &format!("{} is not a worktree of {ws}", worktree.display()),
        );
    };
    let bare = env.root.join(".bare").join(format!("{repo}.git"));
    let gitdir = match worktree_gitdir(&bare, &tree) {
        Ok(dir) => dir,
        Err(Failed(why)) => return refuse(io, &why),
    };
    let lock = gitdir.join(LOCK_NAME);
    let seen = std::fs::symlink_metadata(&lock).ok();
    let first_procs = list_procs();
    let now_ms = i128::from(io.now_ms);
    let mtime_ms = |meta: &std::fs::Metadata| {
        i128::from(meta.mtime()) * 1000 + i128::from(meta.mtime_nsec()) / 1_000_000
    };
    let facts = LockFacts {
        gitdir: &gitdir,
        worktree: &tree,
        lock: seen.as_ref().map(|meta| (meta.is_file(), mtime_ms(meta))),
        now_ms,
        procs: first_procs.as_deref(),
    };

    if let Some(why) = unlock_refusal(&facts) {
        return refuse(io, &why);
    }
    if let Err(why) = remove_if_unchanged(&lock, seen.as_ref(), &gitdir, &tree) {
        return refuse(io, &why);
    }
    let age = (now_ms - seen.as_ref().map_or(now_ms, mtime_ms) + 500).div_euclid(1000);

    audit.record(
        &target,
        true,
        Some(&format!("removed after {age}s")),
        io.err,
    );
    drop(writeln!(
        io.out,
        "removed {} ({age}s old, no git running in {})",
        lock.display(),
        tree.display()
    ));
    Exit::Code(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    const GITDIR: &str = "/r/.bare/app.git/worktrees/app";
    const TREE: &str = "/r/ws1/app";
    const NOW: i128 = 10_000_000;

    fn git(pid: u32, cwd: Option<&str>, command: &str) -> ProcInfo {
        proc_with(pid, "git", command, cwd, &[])
    }

    fn proc_with(
        pid: u32,
        comm: &str,
        command: &str,
        cwd: Option<&str>,
        env: &[(&str, &str)],
    ) -> ProcInfo {
        ProcInfo {
            pid,
            ppid: 1,
            comm: comm.to_owned(),
            command: command.to_owned(),
            cpu_percent: 0.0,
            cpu_seconds: 0.0,
            rss_kb: 0,
            elapsed_seconds: 0.0,
            env: env
                .iter()
                .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
                .collect(),
            cwd: cwd.map(str::to_owned),
            proc_state: None,
        }
    }

    fn pids(procs: &[ProcInfo]) -> Vec<u32> {
        holders_of(procs, Path::new(GITDIR), Path::new(TREE))
            .iter()
            .map(|proc| proc.pid)
            .collect()
    }

    fn refusal(lock: Option<(bool, i128)>, procs: Option<&[ProcInfo]>) -> Option<String> {
        unlock_refusal(&LockFacts {
            gitdir: Path::new(GITDIR),
            worktree: Path::new(TREE),
            lock,
            now_ms: NOW,
            procs,
        })
    }

    #[test]
    fn an_old_lock_with_no_git_running_may_go() {
        assert_eq!(
            refusal(Some((true, NOW - LOCK_MIN_AGE_MS)), Some(&[])),
            None
        );
    }

    #[test]
    fn a_missing_odd_young_or_unjudgeable_lock_is_refused() {
        let old = NOW - LOCK_MIN_AGE_MS - 1;

        assert_eq!(
            refusal(None, Some(&[])),
            Some(format!("there is no {GITDIR}/index.lock; nothing to clear"))
        );
        assert_eq!(
            refusal(Some((false, 0)), Some(&[])),
            Some(format!(
                "{GITDIR}/index.lock is not a plain file; clear it by hand"
            ))
        );
        assert_eq!(
            refusal(Some((true, NOW - LOCK_MIN_AGE_MS + 1000)), Some(&[])),
            Some(format!(
                "{GITDIR}/index.lock is only 59s old; a git may still be running. Wait until it is 60s old"
            ))
        );
        assert_eq!(
            refusal(Some((true, old)), None),
            Some("could not read the process list, so cannot tell whether git is running; nothing was removed".to_owned())
        );
    }

    #[test]
    fn a_live_git_in_the_worktree_is_named_by_pid() {
        let procs = [git(42, Some(TREE), "git status")];

        assert_eq!(
            refusal(Some((true, 0)), Some(&procs)),
            Some("git is running in this worktree (pid 42 git status); wait for it".to_owned())
        );
    }

    #[test]
    fn holders_are_gits_in_scope_and_fail_closed() {
        let deep = format!("{TREE}/src/deep");
        let procs = [
            git(1, Some(TREE), "git status"),
            git(2, Some(&deep), "git status"),
            git(3, Some(GITDIR), "git gc"),
            git(4, Some("/elsewhere"), "git status"),
            git(5, Some("/r/ws1/app-other"), "git status"),
            git(6, None, "git status"),
            git(7, Some("/elsewhere"), &format!("git -C {TREE} status")),
            proc_with(8, "claude", "claude", Some(TREE), &[]),
            proc_with(
                9,
                "git-remote-https",
                "/usr/lib/git-core/git-remote-https origin",
                Some(TREE),
                &[],
            ),
            proc_with(10, "node", "/usr/bin/git status", Some(TREE), &[]),
        ];

        assert_eq!(pids(&procs), vec![1, 2, 3, 6, 7, 9, 10]);
    }

    #[test]
    fn git_variables_and_relative_paths_are_read_from_the_process() {
        let procs = [
            proc_with(1, "lazygit", "lazygit", Some("/x"), &[("GIT_DIR", GITDIR)]),
            proc_with(
                2,
                "lazygit",
                "lazygit",
                Some("/x"),
                &[("GIT_INDEX_FILE", "/r/.bare/app.git/worktrees/app/index")],
            ),
            proc_with(
                3,
                "lazygit",
                "lazygit",
                Some("/x"),
                &[("GIT_DIR", "/other/.git")],
            ),
            git(4, Some(TREE), "git status"),
            proc_with(5, "git", "git status", Some(TREE), &[("GIT_DIR", ".git")]),
            git(6, Some("/r/ws1"), "git -C app status"),
            git(7, Some("/r/ws1"), "git --git-dir=app/.git status"),
            git(8, Some("/elsewhere"), "git -C ../x status"),
            git(9, None, "git -C app status"),
            proc_with(
                10,
                "tool",
                "tool",
                Some("/x"),
                &[("GIT_COMMON_DIR", GITDIR)],
            ),
        ];

        assert_eq!(pids(&procs), vec![1, 2, 4, 5, 6, 7, 9, 10]);
    }
}
