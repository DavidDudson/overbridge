//! `overbridge check --fails-on-base`: the queued command that runs a spec on the branch, then in a
//! throwaway worktree at the base with only the branch's test files copied over.

mod verdict;

use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use ob_cli::Env;
use ob_spawn::wait_within;

use crate::assertions::test_paths;
use crate::flow_git::{git_in, run_bounded};
use verdict::{Verdict, base_verdict};

/// The hidden command the queued check runs.
pub(crate) const COMMAND: &str = "fails-on-base";

const GIT_TIMEOUT_MS: u64 = 120_000;
const GIT_MAX_BYTES: usize = 256 * 1024 * 1024;
/// A backstop only: the check that runs this command holds the real time limit.
const RUN_LIMIT: Duration = Duration::from_hours(4);

fn say(text: &str) {
    // a closed stdout cannot be reported anywhere
    writeln!(std::io::stdout(), "{COMMAND}: {text}").unwrap_or_default();
}

fn git(dir: &Path, args: &[&str]) -> Result<String, String> {
    let mut cmd = git_in(dir);
    cmd.args(["-c", "core.hooksPath=/dev/null"]).args(args);

    run_bounded(cmd, GIT_TIMEOUT_MS, GIT_MAX_BYTES)
        .ok_or_else(|| format!("git {} failed in {}", args.join(" "), dir.display()))
}

fn paths(listing: &str) -> impl Iterator<Item = &str> {
    listing.split('\0').filter(|path| !path.is_empty())
}

/// The changed specs the command names, or all of them when it names none.
///
/// # Errors
/// When it names more than one: one failing spec would hide another that passes on the base.
fn judged<'a>(command: &[String], specs: &'a [String]) -> Result<Vec<&'a str>, String> {
    let named: Vec<&str> = specs
        .iter()
        .map(String::as_str)
        .filter(|spec| {
            command.iter().any(|word| {
                Path::new(spec).ends_with(word.trim_start_matches("./")) && word.contains('.')
            })
        })
        .collect();

    match named.len() {
        0 => Ok(specs.iter().map(String::as_str).collect()),
        1 => Ok(named),
        _ => Err(format!(
            "name one changed spec per run, so none hides behind another (got {})",
            named.join(", ")
        )),
    }
}

/// Run `command` in `dir`, echoing its output: whether it passed, and the output.
fn run(
    command: &[String],
    dir: &Path,
    target_dir: Option<&Path>,
) -> Result<(bool, String), String> {
    let (program, rest) = command.split_first().ok_or("no command to run")?;
    let fault = |error: std::io::Error| format!("could not run {program}: {error}");
    let (mut reader, writer) = std::io::pipe().map_err(fault)?;
    let mut cmd = Command::new(program);
    cmd.args(rest)
        .current_dir(dir)
        .stdout(writer.try_clone().map_err(fault)?)
        .stderr(writer);
    if let Some(target) = target_dir {
        cmd.env("CARGO_TARGET_DIR", target);
    }
    let mut child = cmd.spawn().map_err(fault)?;
    // the command holds the write ends: without this the read never ends
    drop(cmd);
    let mut output = Vec::new();
    let mut chunk = [0_u8; 8192];
    loop {
        let read = reader.read(&mut chunk).map_err(fault)?;
        let Some(bytes) = chunk.get(..read).filter(|bytes| !bytes.is_empty()) else {
            break;
        };
        output.extend_from_slice(bytes);
        std::io::stdout().write_all(bytes).unwrap_or_default();
    }
    let passed = wait_within(&mut child, RUN_LIMIT).is_some_and(|status| status.success());

    Ok((passed, String::from_utf8_lossy(&output).into_owned()))
}

/// Link the worktree's installed packages into the base tree, which has none.
fn link_modules(from: &Path, to: &Path) -> Result<(), String> {
    let ignored = git(
        from,
        &[
            "ls-files",
            "--others",
            "--ignored",
            "--exclude-standard",
            "--directory",
            "-z",
        ],
    )?;
    for path in paths(&ignored).map(Path::new) {
        let link = to.join(path);

        if path.ends_with("node_modules") && link.parent().is_some_and(Path::is_dir) {
            std::os::unix::fs::symlink(from.join(path), &link)
                .map_err(|error| format!("cannot link {}: {error}", path.display()))?;
        }
    }

    Ok(())
}

fn copy(from: &Path, to: &Path, path: &str) -> Result<(), String> {
    let target = to.join(path);

    target
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| std::fs::copy(from.join(path), &target))
        .map(|_| ())
        .map_err(|error| format!("cannot copy {path} to the base tree: {error}"))
}

/// Where one run works.
struct Trees {
    root: PathBuf,
    /// The folder of the command, relative to `root`.
    folder: PathBuf,
    base: PathBuf,
    target_dir: PathBuf,
}

fn prove(trees: &Trees, sha: &str, command: &[String]) -> Result<(Verdict, String), String> {
    let Trees {
        root,
        folder,
        base,
        target_dir,
    } = trees;
    let changed = git(
        root,
        &[
            "diff",
            "--name-only",
            "--no-renames",
            "--diff-filter=d",
            "-z",
            sha,
        ],
    )?;
    let untracked = git(root, &["ls-files", "--others", "--exclude-standard", "-z"])?;
    let is = test_paths().map_err(|error| error.to_string())?;
    let overlay: Vec<&str> = paths(&changed)
        .chain(paths(&untracked))
        .filter(|path| is.support(path))
        .collect();
    let specs: Vec<String> = overlay
        .iter()
        .filter(|path| is.spec(path))
        .map(|path| (*path).to_owned())
        .collect();

    if specs.is_empty() {
        return Err("no spec file changed against the base (a test inside a source file cannot be run without the fix)".to_owned());
    }
    let names = judged(command, &specs)?.join(", ");

    say("running on the branch");
    if !run(command, &root.join(folder), None)?.0 {
        return Ok((Verdict::FailsOnBranch, names));
    }
    let at = base.to_string_lossy();
    git(root, &["worktree", "add", "--detach", "--quiet", &at, sha])?;
    for path in overlay {
        copy(root, base, path)?;
    }
    link_modules(root, base)?;
    say("running on the base code");
    let (passed, output) = run(command, &base.join(folder), Some(target_dir))?;

    Ok((base_verdict(passed, &output), names))
}

fn trees(env: &Env) -> Result<Trees, String> {
    let cwd = env.cwd.canonicalize().map_err(|error| error.to_string())?;
    let root = PathBuf::from(git(&cwd, &["rev-parse", "--show-toplevel"])?.trim_end());
    let ws = env
        .name
        .clone()
        .filter(|name| !name.is_empty())
        .or_else(|| {
            let parent = root.parent()?.file_name()?;

            Some(parent.to_string_lossy().into_owned())
        });
    let ws = ws.ok_or("not inside a workspace")?;
    let tmp = env.meta().join("tmp").join(ws);
    let scratch = tmp.join("scratch");
    std::fs::create_dir_all(&scratch).map_err(|error| error.to_string())?;

    Ok(Trees {
        folder: cwd.strip_prefix(&root).map_or_default(Path::to_path_buf),
        base: scratch.join(format!("{COMMAND}-{}", std::process::id())),
        target_dir: tmp.join(format!("{COMMAND}-target")),
        root,
    })
}

fn attempt(env: &Env, args: &[String]) -> Result<bool, String> {
    let [flag, sha, dashes, command @ ..] = args else {
        return Err("run it as overbridge check <repo> --fails-on-base -- <cmd>".to_owned());
    };
    if flag != "--base" || dashes != "--" {
        return Err("run it as overbridge check <repo> --fails-on-base -- <cmd>".to_owned());
    }
    let trees = trees(env)?;
    let outcome = prove(&trees, sha, command);
    if trees.base.exists() {
        let at = trees.base.to_string_lossy();
        if let Err(why) = git(&trees.root, &["worktree", "remove", "--force", &at]) {
            say(&why);
        }
    }
    let (verdict, names) = outcome?;
    let proven = verdict == Verdict::Proven;
    let word = if proven { "proven" } else { "not proven" };

    say(&format!("{word}: {names}: {}", verdict.reason()));

    Ok(proven)
}

/// Run `ob fails-on-base --base <sha> -- <cmd>`: exit 0 only when the spec is proven.
#[must_use]
pub fn run_fails_on_base(env: &Env, args: &[String]) -> i32 {
    match attempt(env, args) {
        Ok(true) => 0,
        Ok(false) => 1,
        Err(why) => {
            say(&format!("not proven: {why}"));

            1
        }
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::judged;

    fn owned(words: &[&str]) -> Vec<String> {
        words.iter().map(|word| (*word).to_owned()).collect()
    }

    #[rstest]
    #[case::named(&["vitest", "run", "src/a.spec.ts"], Some(vec!["web/src/a.spec.ts"]))]
    #[case::none_named(&["cargo", "test", "-p", "a"], Some(vec!["web/src/a.spec.ts", "web/src/b.spec.ts"]))]
    #[case::two_named(&["vitest", "run", "a.spec.ts", "b.spec.ts"], None)]
    fn specs_judged(#[case] command: &[&str], #[case] expected: Option<Vec<&str>>) {
        let specs = owned(&["web/src/a.spec.ts", "web/src/b.spec.ts"]);

        assert_eq!(judged(&owned(command), &specs).ok(), expected);
    }
}
