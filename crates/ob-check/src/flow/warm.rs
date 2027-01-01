//! `overbridge check --warm`: the builds of the root `warm` block, once per default-branch commit, so
//! checks find them in the shared cache. It holds no ticket and gives way to every check.

use std::collections::BTreeMap;
use std::fs::File;
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use ob_checkq::config::WarmSection;
use ob_checkq::ticket::read_tickets;
use ob_env::Env;
use ob_fs::{LockPolicy, StateLock, SystemPace};
use ob_section::Section as _;

use super::{Exit, HELD_ENV, Sources, Watcher, Who, caps_of, check_env, ignore, modes, refused};
use crate::args::{self, shell};
use crate::flow_heavy::is_heavy;
use crate::queue::{SystemHost, split_live};

/// How long the commands of one commit may take.
const LIMIT: Duration = Duration::from_mins(30);
const GIT_LIMIT: Duration = Duration::from_mins(2);
const POLL: Duration = Duration::from_millis(200);
const KILL_GRACE_MS: u64 = 2_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ended {
    Passed,
    Failed,
    /// A check arrived: nothing is recorded, so the commit is tried again.
    Yielded,
}

/// What every repo of one warm-up shares.
struct Pass<'a> {
    env: &'a Env,
    /// `<meta>/warm`: the worktrees, the last built commits and the logs.
    dir: PathBuf,
    sources: Sources<'a>,
    /// Holds the stop signal, if one arrived.
    watcher: Watcher,
}

pub(super) fn run<'a>(env: &'a Env, sources: Sources<'a>, log: &mut dyn FnMut(&str)) -> Exit {
    let section = read_section(&env.root);
    let section = match section {
        Ok(section) => section,
        Err(why) => return refused(log, &why),
    };

    if section.repos.is_empty() {
        return Exit::Code(0);
    }
    let dir = env.meta().join("warm");
    let policy = LockPolicy::new(Duration::ZERO, LIMIT.saturating_mul(2), POLL);
    // another warm-up holds it: this one has nothing to add
    let Ok(_lock) = StateLock::acquire(&dir.join("lock"), policy, &SystemPace) else {
        return Exit::Code(0);
    };

    let watcher = Watcher::start(KILL_GRACE_MS);
    let pass = Pass {
        env,
        dir,
        sources,
        watcher,
    };

    // one build a pass, so each has the whole limit; the next pass takes the next repo
    let last = pass.dir.join("last");
    let built = std::fs::read_to_string(&last).unwrap_or_default();

    for (repo, commands) in after(&section.repos, &built) {
        match pass.warm(repo, commands, log) {
            Ok(false) => {}
            Ok(true) => {
                if let Err(why) = ob_fs::write_atomic(&last, repo.as_bytes()) {
                    log(&format!("overbridge check --warm: {repo}: {why}"));
                }
                break;
            }
            Err(why) => log(&format!("overbridge check --warm: {repo}: {why}")),
        }
    }
    pass.watcher.finish();

    Exit::Code(0)
}

/// Every repo, starting past the one built last, so a busy repo cannot starve the others.
fn after<'a, V>(
    repos: &'a BTreeMap<String, V>,
    built: &'a str,
) -> impl Iterator<Item = (&'a String, &'a V)> {
    let later = repos.iter().filter(move |(repo, _)| repo.as_str() > built);
    let earlier = repos.iter().filter(move |(repo, _)| repo.as_str() <= built);

    later.chain(earlier)
}

/// The `warm` block of the root config; empty with no config.
fn read_section(root: &Path) -> Result<WarmSection, String> {
    let Ok(text) = ob_config::read_root_text(&root.join("config.yml")) else {
        return Ok(WarmSection::default());
    };
    let top = ob_config::parse_yaml(&text, "config.yml").map_err(|error| error.to_string())?;

    WarmSection::load(&top).map_err(|error| format!("config: {error}"))
}

/// True while any check is queued or running.
fn busy(env: &Env) -> bool {
    let tickets = read_tickets(&env.meta().join("check-queue"), &BTreeMap::default());

    !split_live(tickets, &SystemHost).0.is_empty()
}

impl Pass<'_> {
    /// True when a check is queued or running, or this process was told to stop.
    fn must_yield(&self) -> bool {
        self.watcher.signo() != 0 || busy(self.env)
    }

    /// True when it started a build.
    fn warm(
        &self,
        repo: &str,
        commands: &[String],
        log: &mut dyn FnMut(&str),
    ) -> Result<bool, String> {
        let Self { env, dir, .. } = self;

        let spec = modes::repo_spec(env, repo).map_err(|error| error.to_string())?;
        let bare = ob_git::bare_path(&env.root, repo);

        // cloned by the first workspace, never by this
        if !bare.is_dir() || self.must_yield() {
            return Ok(false);
        }
        let branch = ob_git::default_branch(&env.root, &spec, GIT_LIMIT)
            .map_err(|error| error.to_string())?;
        let head = || {
            ob_git::git_text(
                &bare,
                &[
                    "rev-parse",
                    "--verify",
                    &format!("origin/{branch}^{{commit}}"),
                ],
                GIT_LIMIT,
            )
            .ok_or_else(|| format!("origin/{branch} has no commit"))
        };
        let record = dir.join(format!("{repo}.sha"));
        let done = std::fs::read_to_string(&record).unwrap_or_default();

        if done == head()? {
            return Ok(false);
        }
        let tree = dir.join(repo);

        if !tree.exists() {
            // git still lists a worktree whose folder was deleted by hand
            ob_git::git_text(&bare, &["worktree", "prune"], GIT_LIMIT)
                .ok_or_else(|| "could not prune worktrees".to_owned())?;
            ob_git::add_worktree(&env.root, &spec, &tree, GIT_LIMIT, &mut |line| log(line))
                .map_err(|error| error.to_string())?;
        }
        // read again: adding the worktree fetched
        let sha = head()?;

        ob_git::git_text(
            &tree,
            &["checkout", "--quiet", "--force", "--detach", &sha],
            GIT_LIMIT,
        )
        .ok_or_else(|| format!("could not check out {sha}"))?;

        let ended = self.build(&tree, repo, commands)?;

        if ended == Ended::Yielded {
            return Ok(true);
        }
        ob_fs::write_atomic(&record, sha.as_bytes()).map_err(|error| error.to_string())?;
        let short = sha.get(..10).unwrap_or(&sha);
        let said = match ended {
            Ended::Passed => "warmed".to_owned(),
            Ended::Failed | Ended::Yielded => {
                format!("failed, see {}", dir.join(format!("{repo}.log")).display())
            }
        };

        log(&format!("overbridge check --warm: {repo} {short}: {said}"));

        Ok(true)
    }

    /// The commands in the repo's dev shell, with the environment a check there gets.
    fn build(&self, tree: &Path, repo: &str, commands: &[String]) -> Result<Ended, String> {
        let Self {
            env, dir, sources, ..
        } = self;

        let why = |stop: args::Stop| match stop {
            args::Stop::Refuse(text) => text,
        };
        let config = args::repo_config(env, tree, repo).map_err(why)?;
        let spec = shell::Spec::from_config(&config);
        let output =
            File::create(dir.join(format!("{repo}.log"))).map_err(|error| error.to_string())?;
        let deadline = Instant::now().checked_add(LIMIT);

        for command in commands {
            if self.must_yield() {
                return Ok(Ended::Yielded);
            }
            let argv = vec!["sh".to_owned(), "-c".to_owned(), command.clone()];
            let who = Who {
                ws: "",
                repo,
                review: false,
                heavy: is_heavy(sources.providers, sources.planners, &argv),
            };
            let vars = check_env(
                (sources.providers, sources.planners),
                &caps_of(&config),
                &who,
                &env.meta(),
                sources.vars,
            );
            let inv = shell::invocation(
                repo,
                tree,
                spec.as_ref(),
                shell::Invocation {
                    cmd: argv,
                    cwd: tree.to_path_buf(),
                    env: Vec::new(),
                    stdout: None,
                },
                &shell::System { warn: ignore },
            )
            .map_err(why)?;
            let stdout = output.try_clone().map_err(|error| error.to_string())?;
            let stderr = output.try_clone().map_err(|error| error.to_string())?;
            let mut child = Command::new("nice")
                .args(["-n", "19"])
                .args(&inv.cmd)
                .current_dir(&inv.cwd)
                .envs(vars.iter().chain(&inv.env).map(|(key, value)| (key, value)))
                .env(HELD_ENV, "1")
                .stdin(Stdio::null())
                .stdout(stdout)
                .stderr(stderr)
                .process_group(0)
                .spawn()
                .map_err(|error| error.to_string())?;
            match self.wait(&mut child, deadline)? {
                Ended::Passed => {}
                ended @ (Ended::Failed | Ended::Yielded) => return Ok(ended),
            }
        }

        Ok(Ended::Passed)
    }

    /// Waits for one command, ending its group when a check arrives or the time is up.
    fn wait(&self, child: &mut Child, deadline: Option<Instant>) -> Result<Ended, String> {
        let fault = |error: std::io::Error| error.to_string();

        loop {
            if let Some(status) = child.try_wait().map_err(fault)? {
                return Ok(ended_as(status.success(), self.watcher.signo()));
            }
            let yielded = self.must_yield();
            let ended = if yielded {
                Ended::Yielded
            } else {
                Ended::Failed
            };

            if yielded || deadline.is_some_and(|at| Instant::now() >= at) {
                ob_checkq::run::kill_group(i64::from(child.id()), KILL_GRACE_MS);
                child.wait().map_err(fault)?;

                return Ok(ended);
            }
            ob_checkq::run::pause(POLL.as_millis().try_into().unwrap_or(200));
        }
    }
}

/// A failure after a stop signal is the signal's, not the build's.
const fn ended_as(success: bool, signo: i32) -> Ended {
    match (success, signo) {
        (true, _) => Ended::Passed,
        (false, 0) => Ended::Failed,
        (false, _) => Ended::Yielded,
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn a_pass_starts_past_the_repo_built_last() {
        let repos = BTreeMap::from(["a", "b", "c"].map(|repo| (repo.to_owned(), 0_u8)));

        for (built, want) in [("", "abc"), ("a", "bca"), ("c", "abc"), ("gone", "abc")] {
            let order: String = after(&repos, built)
                .map(|(repo, _)| repo.as_str())
                .collect();

            assert_eq!(order, want, "built {built:?}");
        }
    }
}
