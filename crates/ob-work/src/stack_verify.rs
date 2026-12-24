//! `overbridge stack verify [--fix] [--below a,b]`: the check `gh stack init/link/add/push/submit` needs first.
//!
//! Each lower branch of a stack is lined up with origin (a stale local copy would be force-pushed over the real one, and
//! GitHub closes its PR), then the push is checked to drop nothing from origin. Every failure (usage, a fetch error, a
//! catalog this cannot read, a directory outside a repo) is worded here and exits 1.

use std::path::Path;

use ob_cli::Env;
use ob_cli::stack::{containing, read_stacks};
use serde_json::{Map, Value};

use crate::git::{Out, run_out};
use crate::{Exit, Io};

/// How a local branch stands against `origin/<branch>`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Action {
    /// Not on origin yet: nothing to lose.
    NotPushed,
    /// No local copy: origin's is taken.
    Create,
    /// Local is behind origin: moved to it.
    FastForward,
    /// Local is equal to or ahead of origin: unpushed work, kept.
    Keep,
    /// Neither contains the other: the user decides which side is right.
    Diverged,
}

impl Action {
    const fn word(self) -> &'static str {
        match self {
            Self::NotPushed => "not-pushed",
            Self::Create => "create",
            Self::FastForward => "fast-forward",
            Self::Keep => "keep",
            Self::Diverged => "diverged",
        }
    }
}

/// One lower branch's verdict.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Layer {
    branch: String,
    action: Action,
    /// Whether `--fix` applied the action.
    applied: bool,
    /// Origin commits with no equal patch on the local branch: a push would drop them.
    drops: usize,
    /// Why a push is not safe, when it is not.
    stop: Option<String>,
}

impl Layer {
    fn json(&self) -> Value {
        let mut msg = Map::new();

        msg.insert("branch".to_owned(), self.branch.clone().into());
        msg.insert("action".to_owned(), self.action.word().into());
        msg.insert("applied".to_owned(), self.applied.into());
        msg.insert("drops".to_owned(), self.drops.into());

        if let Some(stop) = &self.stop {
            msg.insert("stop".to_owned(), stop.clone().into());
        }

        Value::Object(msg)
    }
}

/// Git in one folder.
trait Git {
    fn run(&self, args: &[&str]) -> Out;

    fn ok(&self, args: &[&str]) -> bool {
        self.run(args).ok
    }
}

struct In<'a>(&'a Path);

impl Git for In<'_> {
    fn run(&self, args: &[&str]) -> Out {
        run_out(self.0, args)
    }
}

fn action_for(git: &dyn Git, branch: &str) -> Action {
    // fully qualified: a tag named like the branch would win a short name
    let local = format!("refs/heads/{branch}");
    let remote = format!("refs/remotes/origin/{branch}");
    let ancestor =
        |left: &str, second: &str| git.ok(&["merge-base", "--is-ancestor", left, second]);

    if !git.ok(&["rev-parse", "-q", "--verify", &remote]) {
        return Action::NotPushed;
    }

    if !git.ok(&["show-ref", "-q", "--verify", &local]) {
        return Action::Create;
    }

    // equal is an ancestor both ways
    match (ancestor(&local, &remote), ancestor(&remote, &local)) {
        (_, true) => Action::Keep,
        (true, false) => Action::FastForward,
        (false, false) => Action::Diverged,
    }
}

/// Origin commits of `branch` with no equal patch locally; compares patches, so a rewritten branch still passes.
fn drop_count(git: &dyn Git, branch: &str) -> Option<usize> {
    let result = git.run(&[
        "cherry",
        &format!("refs/heads/{branch}"),
        &format!("refs/remotes/origin/{branch}"),
    ]);

    result.ok.then(|| {
        result
            .stdout
            .lines()
            .filter(|line| line.starts_with('+'))
            .count()
    })
}

/// The layer for `branch` as its action calls for: a stop when it diverged or needs a fix, the move applied with `fix`.
fn judge(git: &dyn Git, branch: &str, fix: bool) -> Layer {
    let action = action_for(git, branch);
    let mut layer = Layer {
        branch: branch.to_owned(),
        action,
        applied: false,
        drops: 0,
        stop: None,
    };

    match action {
        Action::Diverged => {
            // the count tells a rewrite that kept every patch (drops 0) from one that lost work
            layer.drops = drop_count(git, branch).unwrap_or(0);
            layer.stop = Some(format!(
                "{branch} and origin/{branch} have diverged ({} origin commits have no equal patch locally). Ask which side is right",
                layer.drops
            ));
        }
        Action::Create | Action::FastForward if fix => apply_move(git, &mut layer),
        Action::Create | Action::FastForward => {
            let what = if action == Action::Create {
                "missing locally"
            } else {
                "behind origin"
            };

            layer.stop = Some(format!("{} is {what}. Run with --fix", layer.branch));
        }
        Action::NotPushed | Action::Keep => {}
    }

    layer
}

/// Create or fast-forward the layer's branch to its origin ref, or stop with why it could not be.
fn apply_move(git: &dyn Git, layer: &mut Layer) {
    let branch = layer.branch.as_str();
    let remote = format!("refs/remotes/origin/{branch}");
    let moved = if layer.action == Action::Create {
        git.run(&["branch", branch, &remote])
    } else {
        git.run(&["branch", "-f", branch, &remote])
    };

    // a branch another workspace holds cannot be moved: that is the right outcome, so say so
    if moved.ok {
        layer.applied = true;
    } else {
        let why = if moved.stderr.is_empty() {
            "another workspace may hold it"
        } else {
            moved.stderr.as_str()
        };

        layer.stop = Some(format!(
            "{branch} could not be moved to origin/{branch}: {why}"
        ));
    }
}

/// Stop the layer when pushing it would drop commits from origin, or when they cannot be compared.
fn check_drops(git: &dyn Git, layer: &mut Layer) {
    let branch = layer.branch.clone();

    match drop_count(git, &branch) {
        None => {
            layer.stop = Some(format!(
                "could not compare {branch} with origin/{branch}: git cherry failed"
            ));
        }
        Some(num) => layer.drops = num,
    }

    if layer.drops > 0 {
        layer.stop = Some(format!(
            "pushing {branch} would drop {} commits from origin/{branch}",
            layer.drops
        ));
    }
}

/// Verify `below` (every branch under the head, bottom first). With `fix`, create and fast-forward moves are applied.
/// A stop leaves the layers above it unjudged: they stack on a branch that is not right yet.
fn verify(git: &dyn Git, below: &[String], fix: bool) -> Vec<Layer> {
    let mut layers = Vec::new();

    for branch in below {
        let mut layer = judge(git, branch, fix);

        if layer.stop.is_none() && layer.action != Action::NotPushed {
            check_drops(git, &mut layer);
        }

        let stopped = layer.stop.is_some();

        layers.push(layer);

        if stopped {
            break;
        }
    }

    layers
}

/// Fetch every lower branch into its tracking ref (an explicit refspec: `remote.origin.fetch` may not cover it); a branch
/// origin does not have is simply not pushed. The first real failure, worded for the user, or none when every fetch
/// worked or only found no such branch.
fn fetch_lower(git: &dyn Git, below: &[String]) -> Option<String> {
    below.iter().find_map(|branch| {
        let spec = format!("+refs/heads/{branch}:refs/remotes/origin/{branch}");
        let result = git.run(&["fetch", "origin", &spec, "--quiet"]);

        if result.ok
            || result
                .stderr
                .to_lowercase()
                .contains("couldn't find remote ref")
        {
            return None;
        }
        let why = if result.stderr.is_empty() {
            "git fetch failed"
        } else {
            result.stderr.as_str()
        };

        Some(format!(
            "could not fetch origin/{branch}, so the lower branches cannot be checked: {why}"
        ))
    })
}

/// The usage line, printed for any argument this command does not read.
const USAGE: &str = "usage: overbridge stack verify [--fix] [--below <branch>,<branch>]";

/// A failure: `overbridge: <message>` on stderr and exit 1.
fn refuse(io: &mut Io<'_>, message: &str) -> Exit {
    writeln!(io.err, "overbridge: {message}").unwrap_or_default();

    Exit::Code(1)
}

/// The arguments after `stack`: `verify` with `--fix` and `--below a,b` (the last of each wins). None for anything else.
fn parse(args: &[&str]) -> Option<(bool, Option<Vec<String>>)> {
    let (mut fix, mut below, mut words) = (false, None, Vec::new());
    let mut rest = args.iter().copied();
    let list = |value: &str| {
        value
            .split(',')
            .filter(|text| !text.is_empty())
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };

    while let Some(left) = rest.next() {
        match left {
            "--fix" => fix = true,
            "--below" => {
                let value = rest.next().filter(|value| !value.starts_with('-'))?;

                below = Some(list(value));
            }
            _ if left.starts_with("--below=") => below = Some(list(left.strip_prefix("--below=")?)),
            _ if left.starts_with('-') => return None,
            _ => words.push(left),
        }
    }

    (words == ["verify"]).then_some((fix, below))
}

/// `stack verify` with its arguments after the command word: JSON, and exit 1 when a push would not be safe.
pub(crate) fn run(env: &Env, args: &[&str], io: &mut Io<'_>) -> Exit {
    let Some((fix, below)) = parse(args) else {
        return refuse(io, USAGE);
    };
    let top = run_out(&env.cwd, &["rev-parse", "--show-toplevel"]);

    if !top.ok || top.stdout.is_empty() {
        return refuse(io, "run this from inside a repo worktree");
    }
    let dir = Path::new(&top.stdout);
    let git = In(dir);
    let branch = git.run(&["branch", "--show-current"]).stdout;
    let layers: Vec<String> = match ob_cli::env::repo_of(&env.root, dir) {
        Some(repo) => {
            let bare = env.root.join(".bare").join(format!("{repo}.git"));
            let Some(stacks) = read_stacks(&bare) else {
                return refuse(io, &format!("cannot read the stacks of {repo}"));
            };

            containing(&stacks, &branch)
                .map_or_default(|text| text.layers.iter().map(|line| line.branch.clone()).collect())
        }
        None => Vec::new(),
    };
    let whole = layers.clone();
    let lower = below.unwrap_or_else(|| {
        let at = layers
            .iter()
            .position(|second| *second == branch)
            .unwrap_or(0);

        layers.iter().take(at).cloned().collect()
    });

    // a stale origin ref would make every later check pass against old data
    let fetched = git.run(&["fetch", "origin", "--quiet"]);

    if !fetched.ok {
        let why = if fetched.stderr.is_empty() {
            "git fetch failed"
        } else {
            fetched.stderr.as_str()
        };

        return refuse(
            io,
            &format!("could not fetch origin, so the lower branches cannot be checked: {why}"),
        );
    }

    if let Some(message) = fetch_lower(&git, &lower) {
        return refuse(io, &message);
    }
    let layers = verify(&git, &lower, fix);
    let depth = match crate::stack_policy::section(env, dir) {
        Ok(found) => crate::stack_policy::depth_stop(&ob_stack::Policy::of(&found), whole.len()),
        Err(message) => return refuse(io, &message),
    };
    let ok = depth.is_none() && layers.iter().all(|line| line.stop.is_none());
    let mut msg = Map::new();

    msg.insert("ok".to_owned(), ok.into());
    msg.insert(
        "layers".to_owned(),
        Value::Array(layers.iter().map(Layer::json).collect()),
    );

    if let Some(stop) = depth {
        msg.insert("depth".to_owned(), stop.into());
    }

    match writeln!(io.out, "{}", Value::Object(msg)) {
        Ok(()) if ok => Exit::Code(0),
        _ => Exit::Code(1),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use std::process::Command;

    /// A bare origin holding `main`, a clone to test in and a second clone to push as someone else.
    struct World {
        keep_dir: tempfile::TempDir,
        work: std::path::PathBuf,
        other: std::path::PathBuf,
    }

    fn git(dir: &Path, args: &[&str]) {
        let out = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@x")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@x")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_SYSTEM", "/dev/null")
            .output()
            .unwrap();

        assert!(
            out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    fn commit(dir: &Path, file: &str) {
        std::fs::write(dir.join(file), file).unwrap();
        git(dir, &["add", "-A"]);
        git(dir, &["commit", "-q", "-m", file]);
    }

    /// `lower` on origin with one commit and a local copy that `setup` then changes; the head `main` is checked out.
    fn world(setup: impl FnOnce(&World)) -> World {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().canonicalize().unwrap();
        let (origin, work, other) = (
            base.join("origin.git"),
            base.join("work"),
            base.join("other"),
        );
        let ws = |pred: &Path| pred.to_str().unwrap().to_owned();

        git(&base, &["init", "-q", "--bare", "-b", "main", &ws(&origin)]);
        git(&base, &["clone", "-q", &ws(&origin), &ws(&work)]);
        commit(&work, "a.txt");
        git(&work, &["push", "-q", "origin", "HEAD:main"]);
        git(&base, &["clone", "-q", &ws(&origin), &ws(&other)]);
        git(&work, &["checkout", "-q", "-b", "lower"]);
        commit(&work, "l.txt");
        git(&work, &["push", "-q", "origin", "lower"]);
        let world = World {
            keep_dir: dir,
            work,
            other,
        };

        setup(&world);
        git(&world.work, &["fetch", "-q", "origin"]);
        git(&world.work, &["checkout", "-q", "main"]);

        world
    }

    /// Origin's `lower` gets a commit from the second clone.
    fn origin_moves(ws: &World) {
        git(&ws.other, &["fetch", "-q"]);
        git(
            &ws.other,
            &["checkout", "-q", "-b", "lower", "origin/lower"],
        );
        commit(&ws.other, "l2.txt");
        git(&ws.other, &["push", "-q", "origin", "lower"]);
    }

    fn judged(ws: &World, fix: bool) -> Vec<Layer> {
        verify(&In(&ws.work), &["lower".to_owned()], fix)
    }

    fn word_and_stop(line: &Layer) -> (&'static str, Option<&str>) {
        (line.action.word(), line.stop.as_deref())
    }

    #[test]
    fn a_branch_equal_to_origin_is_kept_and_drops_nothing() {
        let ws = world(|_| {});

        assert_eq!(
            judged(&ws, false),
            [Layer {
                branch: "lower".to_owned(),
                action: Action::Keep,
                applied: false,
                drops: 0,
                stop: None
            }]
        );
    }

    #[test]
    fn a_branch_ahead_of_origin_is_kept_as_unpushed_work() {
        let ws = world(|ws| commit(&ws.work, "l2.txt"));

        assert_eq!(
            judged(&ws, false).first().map(|line| line.action),
            Some(Action::Keep)
        );
    }

    #[test]
    fn a_tag_named_like_the_branch_does_not_stand_in_for_it() {
        let ws = world(|ws| {
            origin_moves(ws);
            git(&ws.work, &["fetch", "-q", "origin"]);
            git(&ws.work, &["tag", "lower", "origin/lower"]);
        });
        let dry = judged(&ws, false);

        assert_eq!(
            dry.first().map(word_and_stop),
            Some((
                "fast-forward",
                Some("lower is behind origin. Run with --fix")
            ))
        );
        assert!(judged(&ws, true).iter().all(|line| line.stop.is_none()));
    }

    #[test]
    fn behind_origin_stops_until_fix_moves_it() {
        let ws = world(origin_moves);
        let dry = judged(&ws, false);
        let fixed = judged(&ws, true);

        assert_eq!(
            dry.first().and_then(|line| line.stop.as_deref()),
            Some("lower is behind origin. Run with --fix")
        );
        assert_eq!(
            fixed
                .first()
                .map(|line| (line.applied, line.drops, line.stop.clone())),
            Some((true, 0, None))
        );
        let head = |result: &str| {
            Command::new("git")
                .arg("-C")
                .arg(&ws.work)
                .args(["rev-parse", result])
                .output()
                .unwrap()
                .stdout
        };

        assert_eq!(head("lower"), head("origin/lower"));
    }

    #[test]
    fn a_missing_local_branch_is_created_with_fix() {
        let ws = world(|ws| {
            git(&ws.work, &["checkout", "-q", "main"]);
            git(&ws.work, &["branch", "-q", "-D", "lower"]);
        });

        assert_eq!(
            judged(&ws, false)
                .first()
                .and_then(|line| line.stop.clone()),
            Some("lower is missing locally. Run with --fix".to_owned())
        );
        assert_eq!(
            judged(&ws, true)
                .first()
                .map(|line| (line.action, line.applied)),
            Some((Action::Create, true))
        );
    }

    #[test]
    fn diverged_branches_stop_with_the_count_of_origin_commits_lost() {
        let ws = world(|ws| {
            origin_moves(ws);
            commit(&ws.work, "mine.txt");
        });
        let layer = judged(&ws, true).into_iter().next().unwrap();

        assert_eq!(layer.action, Action::Diverged);
        assert_eq!(layer.drops, 1);
        assert_eq!(
            layer.stop.as_deref(),
            Some(
                "lower and origin/lower have diverged (1 origin commits have no equal patch locally). Ask which side is right"
            )
        );
    }

    #[test]
    fn a_branch_origin_lacks_is_not_pushed_and_a_stop_ends_the_walk() {
        let ws = world(origin_moves);
        let below = ["fresh".to_owned(), "lower".to_owned(), "later".to_owned()];
        git(&ws.work, &["branch", "-q", "fresh"]);
        let layers = verify(&In(&ws.work), &below, false);

        assert_eq!(
            layers
                .iter()
                .map(|line| (line.branch.as_str(), line.action.word()))
                .collect::<Vec<_>>(),
            [("fresh", "not-pushed"), ("lower", "fast-forward")]
        );
    }

    #[test]
    fn a_branch_another_worktree_holds_is_reported_not_claimed_moved() {
        let ws = world(origin_moves);
        let held = ws.keep_dir.path().join("held");

        git(
            &ws.work,
            &["worktree", "add", "-q", held.to_str().unwrap(), "lower"],
        );
        let layer = judged(&ws, true).into_iter().next().unwrap();

        assert!(!layer.applied);
        assert!(
            layer
                .stop
                .is_some_and(|text| text.starts_with("lower could not be moved to origin/lower: "))
        );
    }

    #[test]
    fn a_rewrite_that_kept_every_patch_drops_nothing() {
        let ws = world(|ws| {
            git(&ws.work, &["checkout", "-q", "lower"]);
            git(
                &ws.work,
                &[
                    "commit",
                    "-q",
                    "--amend",
                    "--no-edit",
                    "--date",
                    "2020-01-01T00:00:00",
                ],
            );
        });
        let layer = judged(&ws, false).into_iter().next().unwrap();

        assert_eq!((layer.action, layer.drops), (Action::Diverged, 0));
    }

    #[test]
    fn fetching_lower_branches_reaches_a_clone_whose_refspec_is_narrow() {
        let ws = world(|ws| {
            git(
                &ws.work,
                &[
                    "config",
                    "remote.origin.fetch",
                    "+refs/heads/main:refs/remotes/origin/main",
                ],
            );
            git(&ws.work, &["update-ref", "-d", "refs/remotes/origin/lower"]);
        });
        let below = ["lower".to_owned(), "nope".to_owned()];

        assert_eq!(fetch_lower(&In(&ws.work), &below), None);
        git(
            &ws.work,
            &["rev-parse", "--verify", "refs/remotes/origin/lower"],
        );
    }

    #[test]
    fn a_fetch_failure_other_than_a_missing_branch_names_the_branch() {
        let ws = world(|_| {});

        git(
            &ws.work,
            &["remote", "set-url", "origin", "/nonexistent/origin.git"],
        );
        let message = fetch_lower(&In(&ws.work), &["lower".to_owned()]).unwrap();

        assert!(
            message.starts_with(
                "could not fetch origin/lower, so the lower branches cannot be checked: "
            ),
            "{message}"
        );
    }

    /// What `run` printed to stderr and exited with, from `cwd`.
    fn ran(cwd: &Path, args: &[&str]) -> (Exit, String) {
        let env = Env {
            cwd: cwd.to_path_buf(),
            root: cwd.to_path_buf(),
            name: None,
        };
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let exit = run(
            &env,
            args,
            &mut Io {
                now_ms: 0,
                out: &mut out,
                err: &mut err,
            },
        );

        (exit, String::from_utf8(err).unwrap())
    }

    #[rstest]
    #[case(&["verify", "--rebase"], "overbridge: usage: overbridge stack verify [--fix] [--below <branch>,<branch>]\n")]
    #[case(&[], "overbridge: usage: overbridge stack verify [--fix] [--below <branch>,<branch>]\n")]
    #[case(&["verify"], "overbridge: run this from inside a repo worktree\n")]
    fn failures_are_worded_here_and_exit_1(#[case] args: &[&str], #[case] want: &str) {
        let dir = tempfile::tempdir().unwrap();
        let (exit, err) = ran(&dir.path().canonicalize().unwrap(), args);

        assert_eq!((exit, err.as_str()), (Exit::Code(1), want));
    }

    #[rstest]
    #[case(&["verify"], Some((false, None)))]
    #[case(&["verify", "--fix"], Some((true, None)))]
    #[case(&["--fix", "verify"], Some((true, None)))]
    #[case(&["verify", "--below", "a,,b"], Some((false, Some(vec!["a", "b"]))))]
    #[case(&["verify", "--below=a", "--below", "c"], Some((false, Some(vec!["c"]))))]
    #[case(&["verify", "--below", ""], Some((false, Some(vec![]))))]
    #[case(&[], None)]
    #[case(&["verify", "extra"], None)]
    #[case(&["verify", "--below"], None)]
    #[case(&["verify", "--below", "--fix"], None)]
    #[case(&["verify", "--rebase"], None)]
    #[case(&["verify", "--fix=1"], None)]
    #[case(&["verify", "--"], None)]
    fn arguments_parse_as_typescript_reads_them(
        #[case] args: &[&str],
        #[case] want: Option<(bool, Option<Vec<&str>>)>,
    ) {
        let want = want.map(|(func, second)| {
            (
                func,
                second.map(|second| second.into_iter().map(str::to_owned).collect::<Vec<_>>()),
            )
        });

        assert_eq!(parse(args), want);
    }
}
