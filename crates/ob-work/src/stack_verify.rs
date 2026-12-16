//! `overbridge stack verify [--fix] [--below a,b]`: the check `gh stack init/link/add/push/submit` needs first.
//!
//! Each lower branch of a stack is lined up with origin (a stale local copy would be force-pushed over the real one, and
//! GitHub closes its PR), then the push is checked to drop nothing from origin. A failure or an argument TypeScript words
//! (usage, a fetch error, a catalog this cannot read) is left to TypeScript before anything is printed.

use std::io::Write;
use std::path::Path;

use ob_cli::Env;
use ob_cli::stack::{read_stacks, stack_of};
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
        let mut m = Map::new();

        m.insert("branch".to_owned(), self.branch.clone().into());
        m.insert("action".to_owned(), self.action.word().into());
        m.insert("applied".to_owned(), self.applied.into());
        m.insert("drops".to_owned(), self.drops.into());

        if let Some(stop) = &self.stop {
            m.insert("stop".to_owned(), stop.clone().into());
        }

        Value::Object(m)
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
    let ancestor = |a: &str, b: &str| git.ok(&["merge-base", "--is-ancestor", a, b]);

    if !git.ok(&["rev-parse", "-q", "--verify", &remote]) {
        return Action::NotPushed;
    }

    if !git.ok(&["show-ref", "-q", "--verify", &local]) {
        return Action::Create;
    }

    // equal is an ancestor both ways
    match (ancestor(&local, &remote), ancestor(&remote, &local)) {
        (true, true) | (false, true) => Action::Keep,
        (true, false) => Action::FastForward,
        (false, false) => Action::Diverged,
    }
}

/// Origin commits of `branch` with no equal patch locally; compares patches, so a rewritten branch still passes.
fn drop_count(git: &dyn Git, branch: &str) -> Option<usize> {
    let r = git.run(&[
        "cherry",
        &format!("refs/heads/{branch}"),
        &format!("refs/remotes/origin/{branch}"),
    ]);

    r.ok.then(|| r.stdout.lines().filter(|l| l.starts_with('+')).count())
}

/// Verify `below` (every branch under the head, bottom first). With `fix`, create and fast-forward moves are applied.
/// A stop leaves the layers above it unjudged: they stack on a branch that is not right yet.
fn verify(git: &dyn Git, below: &[String], fix: bool) -> Vec<Layer> {
    let mut layers = Vec::new();

    for branch in below {
        let action = action_for(git, branch);
        let remote = format!("refs/remotes/origin/{branch}");
        let mut layer = Layer {
            branch: branch.clone(),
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
                    "{branch} and origin/{branch} have diverged ({} origin commits have no equal patch locally): ask which side is right",
                    layer.drops
                ));
            }
            Action::Create | Action::FastForward if fix => {
                let moved = if action == Action::Create {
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
            Action::Create | Action::FastForward => {
                let what = if action == Action::Create {
                    "missing locally"
                } else {
                    "behind origin"
                };

                layer.stop = Some(format!("{branch} is {what}: run with --fix"));
            }
            Action::NotPushed | Action::Keep => {}
        }

        if layer.stop.is_none() && action != Action::NotPushed {
            match drop_count(git, branch) {
                None => {
                    layer.stop = Some(format!(
                        "could not compare {branch} with origin/{branch}: git cherry failed"
                    ));
                }
                Some(n) => layer.drops = n,
            }

            if layer.drops > 0 {
                layer.stop = Some(format!(
                    "pushing {branch} would drop {} commits from origin/{branch}",
                    layer.drops
                ));
            }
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
/// origin does not have is simply not pushed. True when every fetch worked or only found no such branch.
fn fetch_lower(git: &dyn Git, below: &[String]) -> bool {
    below.iter().all(|branch| {
        let spec = format!("+refs/heads/{branch}:refs/remotes/origin/{branch}");
        let r = git.run(&["fetch", "origin", &spec, "--quiet"]);

        r.ok || r.stderr.to_lowercase().contains("couldn't find remote ref")
    })
}

/// The arguments after `stack`: `verify` with `--fix` and `--below a,b` (the last of each wins). None for anything else.
fn parse(args: &[&str]) -> Option<(bool, Option<Vec<String>>)> {
    let (mut fix, mut below, mut words) = (false, None, Vec::new());
    let mut rest = args.iter().copied();
    let list = |v: &str| {
        v.split(',')
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };

    while let Some(a) = rest.next() {
        match a {
            "--fix" => fix = true,
            "--below" => {
                let v = rest.next().filter(|v| !v.starts_with('-'))?;

                below = Some(list(v));
            }
            _ if a.starts_with("--below=") => below = Some(list(a.strip_prefix("--below=")?)),
            _ if a.starts_with('-') => return None,
            _ => words.push(a),
        }
    }

    (words == ["verify"]).then_some((fix, below))
}

/// `stack verify` with its arguments after the command word: JSON, and exit 1 when a push would not be safe.
pub(crate) fn run(env: &Env, args: &[&str], io: &mut Io<'_>) -> Exit {
    let Some((fix, below)) = parse(args) else {
        return Exit::Fallback;
    };
    let top = run_out(&env.cwd, &["rev-parse", "--show-toplevel"]);

    if !top.ok || top.stdout.is_empty() {
        return Exit::Fallback;
    }
    let dir = Path::new(&top.stdout);
    let git = In(dir);
    let branch = git.run(&["branch", "--show-current"]).stdout;
    let layers: Vec<String> = match ob_cli::env::repo_of(&env.root, dir) {
        Some(repo) => {
            let bare = env.root.join(".bare").join(format!("{repo}.git"));
            let Some(stacks) = read_stacks(&bare) else {
                return Exit::Fallback;
            };

            stack_of(&stacks, &branch)
                .map(|s| s.layers.iter().map(|l| l.branch.clone()).collect())
                .unwrap_or_default()
        }
        None => Vec::new(),
    };
    let lower = below.unwrap_or_else(|| {
        let at = layers.iter().position(|b| *b == branch).unwrap_or(0);

        layers.iter().take(at).cloned().collect()
    });

    // a stale origin ref would make every later check pass against old data
    if !git.ok(&["fetch", "origin", "--quiet"]) || !fetch_lower(&git, &lower) {
        return Exit::Fallback;
    }
    let layers = verify(&git, &lower, fix);
    let ok = layers.iter().all(|l| l.stop.is_none());
    let mut m = Map::new();

    m.insert("ok".to_owned(), ok.into());
    m.insert(
        "layers".to_owned(),
        Value::Array(layers.iter().map(Layer::json).collect()),
    );

    match writeln!(io.out, "{}", Value::Object(m)) {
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
        _dir: tempfile::TempDir,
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
        let w = |p: &Path| p.to_str().unwrap().to_owned();

        git(&base, &["init", "-q", "--bare", "-b", "main", &w(&origin)]);
        git(&base, &["clone", "-q", &w(&origin), &w(&work)]);
        commit(&work, "a.txt");
        git(&work, &["push", "-q", "origin", "HEAD:main"]);
        git(&base, &["clone", "-q", &w(&origin), &w(&other)]);
        git(&work, &["checkout", "-q", "-b", "lower"]);
        commit(&work, "l.txt");
        git(&work, &["push", "-q", "origin", "lower"]);
        let world = World {
            _dir: dir,
            work,
            other,
        };

        setup(&world);
        git(&world.work, &["fetch", "-q", "origin"]);
        git(&world.work, &["checkout", "-q", "main"]);

        world
    }

    /// Origin's `lower` gets a commit from the second clone.
    fn origin_moves(w: &World) {
        git(&w.other, &["fetch", "-q"]);
        git(&w.other, &["checkout", "-q", "-b", "lower", "origin/lower"]);
        commit(&w.other, "l2.txt");
        git(&w.other, &["push", "-q", "origin", "lower"]);
    }

    fn judged(w: &World, fix: bool) -> Vec<Layer> {
        verify(&In(&w.work), &["lower".to_owned()], fix)
    }

    fn word_and_stop(l: &Layer) -> (&'static str, Option<&str>) {
        (l.action.word(), l.stop.as_deref())
    }

    #[test]
    fn a_branch_equal_to_origin_is_kept_and_drops_nothing() {
        let w = world(|_| {});

        assert_eq!(
            judged(&w, false),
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
        let w = world(|w| commit(&w.work, "l2.txt"));

        assert_eq!(
            judged(&w, false).first().map(|l| l.action),
            Some(Action::Keep)
        );
    }

    #[test]
    fn a_tag_named_like_the_branch_does_not_stand_in_for_it() {
        let w = world(|w| {
            origin_moves(w);
            git(&w.work, &["fetch", "-q", "origin"]);
            git(&w.work, &["tag", "lower", "origin/lower"]);
        });
        let dry = judged(&w, false);

        assert_eq!(
            dry.first().map(word_and_stop),
            Some((
                "fast-forward",
                Some("lower is behind origin: run with --fix")
            ))
        );
        assert!(judged(&w, true).iter().all(|l| l.stop.is_none()));
    }

    #[test]
    fn behind_origin_stops_until_fix_moves_it() {
        let w = world(origin_moves);
        let dry = judged(&w, false);
        let fixed = judged(&w, true);

        assert_eq!(
            dry.first().and_then(|l| l.stop.as_deref()),
            Some("lower is behind origin: run with --fix")
        );
        assert_eq!(
            fixed.first().map(|l| (l.applied, l.drops, l.stop.clone())),
            Some((true, 0, None))
        );
        let head = |r: &str| {
            Command::new("git")
                .arg("-C")
                .arg(&w.work)
                .args(["rev-parse", r])
                .output()
                .unwrap()
                .stdout
        };

        assert_eq!(head("lower"), head("origin/lower"));
    }

    #[test]
    fn a_missing_local_branch_is_created_with_fix() {
        let w = world(|w| {
            git(&w.work, &["checkout", "-q", "main"]);
            git(&w.work, &["branch", "-q", "-D", "lower"]);
        });

        assert_eq!(
            judged(&w, false).first().and_then(|l| l.stop.clone()),
            Some("lower is missing locally: run with --fix".to_owned())
        );
        assert_eq!(
            judged(&w, true).first().map(|l| (l.action, l.applied)),
            Some((Action::Create, true))
        );
    }

    #[test]
    fn diverged_branches_stop_with_the_count_of_origin_commits_lost() {
        let w = world(|w| {
            origin_moves(w);
            commit(&w.work, "mine.txt");
        });
        let layer = judged(&w, true).into_iter().next().unwrap();

        assert_eq!(layer.action, Action::Diverged);
        assert_eq!(layer.drops, 1);
        assert_eq!(
            layer.stop.as_deref(),
            Some(
                "lower and origin/lower have diverged (1 origin commits have no equal patch locally): ask which side is right"
            )
        );
    }

    #[test]
    fn a_branch_origin_lacks_is_not_pushed_and_a_stop_ends_the_walk() {
        let w = world(origin_moves);
        let below = ["fresh".to_owned(), "lower".to_owned(), "later".to_owned()];
        git(&w.work, &["branch", "-q", "fresh"]);
        let layers = verify(&In(&w.work), &below, false);

        assert_eq!(
            layers
                .iter()
                .map(|l| (l.branch.as_str(), l.action.word()))
                .collect::<Vec<_>>(),
            [("fresh", "not-pushed"), ("lower", "fast-forward")]
        );
    }

    #[test]
    fn a_branch_another_worktree_holds_is_reported_not_claimed_moved() {
        let w = world(origin_moves);
        let held = w._dir.path().join("held");

        git(
            &w.work,
            &["worktree", "add", "-q", held.to_str().unwrap(), "lower"],
        );
        let layer = judged(&w, true).into_iter().next().unwrap();

        assert!(!layer.applied);
        assert!(
            layer
                .stop
                .is_some_and(|s| s.starts_with("lower could not be moved to origin/lower: "))
        );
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
        let want = want.map(|(f, b)| {
            (
                f,
                b.map(|b| b.into_iter().map(str::to_owned).collect::<Vec<_>>()),
            )
        });

        assert_eq!(parse(args), want);
    }
}
