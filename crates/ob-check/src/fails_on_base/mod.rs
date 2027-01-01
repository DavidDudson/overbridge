//! `overbridge check --fails-on-base`: the queued command that runs a spec on the branch, then in a
//! throwaway worktree at the base with only the branch's test files copied over.

mod modules;
mod verdict;

use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use ob_env::Env;
use ob_spawn::wait_within;

use crate::assertions::{GateError, TestPaths, test_paths};
use crate::changed::Planner;
use crate::flow_git::run_bounded;
use modules::{link_modules, with_local_bins};
use ob_git::GitCall;
use verdict::{Verdict, base_verdict};

/// The hidden command the queued check runs.
pub(crate) const COMMAND: &str = "fails-on-base";

const GIT_TIMEOUT_MS: u64 = 120_000;
const GIT_MAX_BYTES: usize = 256 * 1024 * 1024;
/// A backstop only: the check that runs this command holds the real time limit.
const RUN_LIMIT: Duration = Duration::from_hours(4);

/// Why nothing could be judged.
#[derive(Debug, thiserror::Error)]
enum Error {
    #[error("run it as overbridge check <repo> --fails-on-base -- <cmd>")]
    Usage,
    #[error("not inside a workspace")]
    NoWorkspace,
    #[error("git {args} failed in {}", dir.display())]
    Git { args: String, dir: PathBuf },
    #[error("{}: {source}", path.display())]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error(transparent)]
    Gate(#[from] GateError),
    #[error(
        "no spec file changed against the base (a test inside a source file cannot be run without the fix)"
    )]
    NoSpec,
    #[error("the command names {0}, which did not change against the base")]
    UnchangedSpec(String),
    #[error("name one changed spec in the command, so none hides behind another (changed: {0})")]
    Unnamed(String),
}

impl Error {
    fn io(path: &Path) -> impl FnOnce(std::io::Error) -> Self + use<> {
        let path = path.to_path_buf();

        move |source| Self::Io { path, source }
    }
}

fn say(text: &str) {
    // a closed stdout cannot be reported anywhere
    writeln!(std::io::stdout(), "{COMMAND}: {text}").unwrap_or_default();
}

fn git(dir: &Path, args: &[&str]) -> Result<String, Error> {
    let call = GitCall::at(dir)
        .args(["-c", "core.hooksPath=/dev/null"])
        .args(args);

    run_bounded(call, GIT_TIMEOUT_MS, GIT_MAX_BYTES).ok_or_else(|| Error::Git {
        args: args.join(" "),
        dir: dir.to_path_buf(),
    })
}

fn paths(listing: &str) -> impl Iterator<Item = &str> {
    listing.split('\0').filter(|path| !path.is_empty())
}

/// Whether `word` of a command is the path of `spec` or a tail of it.
fn names(word: &str, spec: &str) -> bool {
    let word = word.trim_start_matches("./");

    word.contains('.') && Path::new(spec).ends_with(word)
}

/// Whether `target`, as a test flag takes it, is the file name of `spec`.
fn is_target(target: &str, spec: &str) -> bool {
    Path::new(spec)
        .file_name()
        .and_then(|name| name.to_str())
        .and_then(|name| name.split('.').next())
        == Some(target)
}

/// The one changed spec the run is about.
///
/// # Errors
/// When the command picks none or several of several changed specs, or names an unchanged one.
fn judged<'a>(
    planners: &[Planner],
    command: &[String],
    specs: &'a [String],
    is: &TestPaths,
) -> Result<&'a str, Error> {
    let targets: Vec<String> = planners
        .iter()
        .flat_map(|planner| (planner.spec_targets)(command))
        .collect();
    let named: Vec<&str> = specs
        .iter()
        .map(String::as_str)
        .filter(|spec| {
            command.iter().any(|word| names(word, spec))
                || targets.iter().any(|target| is_target(target, spec))
        })
        .collect();
    let unchanged = command
        .iter()
        .map(String::as_str)
        .find(|word| is.spec(word) && !specs.iter().any(|spec| names(word, spec)))
        .or_else(|| {
            targets
                .iter()
                .map(String::as_str)
                .find(|target| !specs.iter().any(|spec| is_target(target, spec)))
        });

    match (named.as_slice(), unchanged, specs) {
        (_, Some(word), _) => Err(Error::UnchangedSpec(word.to_owned())),
        ([one], None, _) => Ok(one),
        ([], None, [only]) => Ok(only),
        _ => Err(Error::Unnamed(specs.join(", "))),
    }
}

/// Run `command` in `dir` of the tree at `root`, echoing its output: whether it passed, and the output.
fn run(
    command: &[String],
    root: &Path,
    dir: &Path,
    build_dir: &[(&str, &Path)],
) -> Result<(bool, String), Error> {
    let (program, rest) = command.split_first().ok_or(Error::Usage)?;
    let fault = || Error::io(Path::new(program));
    let (mut reader, writer) = std::io::pipe().map_err(fault())?;
    let path = with_local_bins(dir, root, &std::env::var_os("PATH").unwrap_or_default());
    let mut cmd = Command::new(program);
    cmd.args(rest)
        .current_dir(dir)
        .env("PATH", path)
        .stdout(writer.try_clone().map_err(fault())?)
        .stderr(writer);
    cmd.envs(build_dir.iter().copied());
    let mut child = cmd.spawn().map_err(fault())?;
    // the command holds the write ends: without this the read never ends
    drop(cmd);
    let mut output = Vec::new();
    let mut chunk = [0_u8; 8192];
    loop {
        let read = reader.read(&mut chunk).map_err(fault())?;
        let Some(bytes) = chunk.get(..read).filter(|bytes| !bytes.is_empty()) else {
            break;
        };
        output.extend_from_slice(bytes);
        std::io::stdout().write_all(bytes).unwrap_or_default();
    }
    let passed = wait_within(&mut child, RUN_LIMIT).is_some_and(|status| status.success());

    Ok((passed, String::from_utf8_lossy(&output).into_owned()))
}

fn copy(from: &Path, to: &Path, path: &str) -> Result<(), Error> {
    let target = to.join(path);

    target
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| std::fs::copy(from.join(path), &target))
        .map(|_| ())
        .map_err(Error::io(&target))
}

/// Remove the base trees that runs which were killed left behind. One that cannot be removed, such as
/// another repo's, is reported and left.
fn sweep(root: &Path, scratch: &Path) -> Result<(), Error> {
    for entry in std::fs::read_dir(scratch).map_err(Error::io(scratch))? {
        let entry = entry.map_err(Error::io(scratch))?;
        let dead = entry
            .file_name()
            .to_str()
            .and_then(|name| name.strip_prefix(COMMAND)?.strip_prefix('-')?.parse().ok())
            .is_some_and(|pid: u32| !ob_fs::liveness::pid_alive(pid));

        if dead {
            let at = entry.path();
            if let Err(why) = git(
                root,
                &["worktree", "remove", "--force", &at.to_string_lossy()],
            ) {
                say(&why.to_string());
            }
        }
    }

    Ok(())
}

/// Where one run works.
struct Trees {
    root: PathBuf,
    /// The folder of the command, relative to `root`.
    folder: PathBuf,
    base: PathBuf,
    target_dir: PathBuf,
}

fn prove(
    trees: &Trees,
    planners: &[Planner],
    sha: &str,
    command: &[String],
) -> Result<(Verdict, String), Error> {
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
    let is = test_paths()?;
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
        return Err(Error::NoSpec);
    }
    let name = judged(planners, command, &specs, &is)?.to_owned();

    say("running on the branch");
    if !run(command, root, &root.join(folder), &[])?.0 {
        return Ok((Verdict::FailsOnBranch, name));
    }
    let at = base.to_string_lossy();
    git(root, &["worktree", "add", "--detach", "--quiet", &at, sha])?;
    for path in overlay {
        copy(root, base, path)?;
    }
    let ignored = git(
        root,
        &[
            "ls-files",
            "--others",
            "--ignored",
            "--exclude-standard",
            "--directory",
            "-z",
        ],
    )?;
    link_modules(paths(&ignored), root, base)?;
    say("running on the base code");
    let build_dir: Vec<(&str, &Path)> = planners
        .iter()
        .filter_map(|planner| Some((planner.build_dir_env?, target_dir.as_path())))
        .collect();
    let (passed, output) = run(command, base, &base.join(folder), &build_dir)?;

    Ok((base_verdict(passed, &output), name))
}

fn trees(env: &Env) -> Result<Trees, Error> {
    let cwd = env.cwd.canonicalize().map_err(Error::io(&env.cwd))?;
    let root = PathBuf::from(git(&cwd, &["rev-parse", "--show-toplevel"])?.trim_end());
    let ws = env
        .name
        .clone()
        .filter(|name| !name.is_empty())
        .or_else(|| {
            let parent = root.parent()?.file_name()?;

            Some(parent.to_string_lossy().into_owned())
        });
    let ws = ws.ok_or(Error::NoWorkspace)?;
    let tmp = env.meta().join("tmp").join(ws);
    let scratch = tmp.join("scratch");
    std::fs::create_dir_all(&scratch).map_err(Error::io(&scratch))?;
    sweep(&root, &scratch)?;

    Ok(Trees {
        folder: cwd.strip_prefix(&root).map_or_default(Path::to_path_buf),
        base: scratch.join(format!("{COMMAND}-{}", std::process::id())),
        target_dir: tmp.join(format!("{COMMAND}-target")),
        root,
    })
}

fn attempt(env: &Env, planners: &[Planner], args: &[String]) -> Result<bool, Error> {
    let [flag, sha, dashes, command @ ..] = args else {
        return Err(Error::Usage);
    };
    if flag != "--base" || dashes != "--" {
        return Err(Error::Usage);
    }
    let trees = trees(env)?;
    let outcome = prove(&trees, planners, sha, command);
    if trees.base.exists() {
        let at = trees.base.to_string_lossy();
        if let Err(why) = git(&trees.root, &["worktree", "remove", "--force", &at]) {
            say(&why.to_string());
        }
    }
    let (verdict, name) = outcome?;
    let proven = verdict == Verdict::Proven;
    let word = if proven { "proven" } else { "not proven" };

    say(&format!("{word}: {name}: {}", verdict.reason()));

    Ok(proven)
}

/// Run `ob fails-on-base --base <sha> -- <cmd>`: exit 0 only when the spec is proven.
#[must_use]
pub fn run_fails_on_base(env: &Env, planners: &[Planner], args: &[String]) -> i32 {
    match attempt(env, planners, args) {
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

    use super::{Planner, judged, test_paths};

    /// Stands in for a build tool whose flags name a spec.
    const PLANNERS: &[Planner] = &[Planner {
        spec_targets: |command| {
            command
                .iter()
                .filter_map(|word| word.strip_prefix("--only=").map(str::to_owned))
                .collect()
        },
        ..Planner::NONE
    }];

    fn owned(words: &[&str]) -> Vec<String> {
        words.iter().map(|word| (*word).to_owned()).collect()
    }

    const BOTH: [&str; 2] = ["web/src/a.spec.ts", "web/tests/b.rs"];

    #[rstest]
    #[case::named(&["vitest", "run", "src/a.spec.ts"], &BOTH, Some("web/src/a.spec.ts"))]
    #[case::by_stem(&["build", "--only=b"], &BOTH, Some("web/tests/b.rs"))]
    #[case::only_one(&["build"], &["web/tests/b.rs"], Some("web/tests/b.rs"))]
    #[case::none_of_two(&["build"], &BOTH, None)]
    #[case::a_package_is_no_spec(&["build", "-p", "a"], &BOTH, None)]
    #[case::unchanged_target(&["build", "--only=c"], &["web/tests/b.rs"], None)]
    #[case::two_named(&["vitest", "a.spec.ts", "tests/b.rs"], &BOTH, None)]
    #[case::unchanged_named(&["vitest", "c.spec.ts"], &["web/src/a.spec.ts"], None)]
    fn the_spec_judged(
        #[case] command: &[&str],
        #[case] specs: &[&str],
        #[case] expected: Option<&str>,
    ) {
        let specs = owned(specs);
        let is = test_paths().unwrap();

        assert_eq!(
            judged(PLANNERS, &owned(command), &specs, &is).ok(),
            expected
        );
    }
}
