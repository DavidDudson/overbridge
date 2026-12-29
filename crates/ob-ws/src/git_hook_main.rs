use std::cell::Cell;
use std::io::Write as _;
use std::path::{Component, Path};
use std::process::Command;
use std::time::Duration;

use ob_config::{load_config_file, load_root_layers};

use crate::git_env::Env;
use crate::git_hook::{GitHookHost, GitHookSite, run_git_hook};

/// `status --porcelain` of a big tree on a cold cache is the slowest read.
const GIT_LIMIT: Duration = Duration::from_secs(60);

struct Process {
    root: std::path::PathBuf,
    git_limit: Duration,
    /// A read that timed out answers like a failed one, which would pass the hook, so the exit code must not.
    timed_out: Cell<bool>,
}

impl Process {
    const fn new(root: std::path::PathBuf, git_limit: Duration) -> Self {
        Self {
            root,
            git_limit,
            timed_out: Cell::new(false),
        }
    }

    fn exit_code(&self, code: i32) -> i32 {
        if !self.timed_out.get() {
            return code;
        }
        self.say("overbridge: git timed out in the git hook, so the hook failed. Try again");

        1
    }
}

impl GitHookHost for Process {
    fn git(&self, env: &Env, cwd: &Path, args: &[&str]) -> Option<String> {
        let mut command = Command::new("git");
        command
            .args(args)
            .current_dir(cwd)
            .env_clear()
            .envs(env)
            .env("GIT_OPTIONAL_LOCKS", "0");
        let out = ob_spawn::capture(&mut command, self.git_limit)
            .inspect_err(|err| {
                if err.kind() == std::io::ErrorKind::TimedOut {
                    self.timed_out.set(true);
                }
            })
            .ok()?;

        out.success.then_some(out.stdout)
    }

    fn pre_commit(&self, top: &Path) -> Option<(bool, Option<String>)> {
        let layers = load_root_layers(&self.root.join("config.yml")).ok()?;
        let repo = repo_of(&self.root, top);
        let config =
            load_config_file(&top.join("overbridge.yml"), repo.as_deref(), &layers, None).ok()?;
        let skip = config
            .pointer("/preCommit/skip")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(true);
        let run = config
            .pointer("/preCommit/run")
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned);

        Some((skip, run))
    }

    fn run(&self, cmd: &[String], cwd: &Path, env: &Env) -> i32 {
        let Some((program, args)) = cmd.split_first() else {
            return 1;
        };

        Command::new(program)
            .args(args)
            .current_dir(cwd)
            .env_clear()
            .envs(env)
            .status()
            .map_or(1, |status| status.code().unwrap_or(1))
    }

    fn say(&self, line: &str) {
        // a closed stderr cannot be reported anywhere
        writeln!(std::io::stderr(), "{line}").unwrap_or_default();
    }
}

/// The second folder under `root`; none when either of the first two is hidden.
fn repo_of(root: &Path, dir: &Path) -> Option<String> {
    let mut names = dir
        .strip_prefix(root)
        .ok()?
        .components()
        .filter_map(|part| match part {
            Component::Normal(name) => name.to_str(),
            Component::Prefix(_)
            | Component::RootDir
            | Component::CurDir
            | Component::ParentDir => None,
        });
    let (ws, repo) = (names.next()?, names.next()?);

    (!ws.starts_with('.') && !repo.starts_with('.')).then(|| repo.to_owned())
}

/// Returns the exit code git sees. `root` is the workspaces root, `own` the command that runs overbridge.
#[must_use]
pub fn git_hook_main(args: &[String], root: std::path::PathBuf, own: Vec<String>) -> i32 {
    let site = GitHookSite {
        env: std::env::vars().collect(),
        cwd: std::env::current_dir().unwrap_or_default(),
        in_workspace: std::env::var("OVERBRIDGE_NAME").is_ok_and(|name| !name.is_empty()),
        own,
    };

    let process = Process::new(root, GIT_LIMIT);
    let code = run_git_hook(args, &site, &process);

    process.exit_code(code)
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn a_git_read_past_its_limit_fails_the_hook() {
        let process = Process::new(std::path::PathBuf::new(), Duration::ZERO);

        let read = process.git(
            &std::env::vars().collect(),
            Path::new("."),
            &["-c", "alias.wait=!sleep 1", "wait"],
        );

        assert_eq!((read, process.exit_code(0)), (None, 1));
    }
}
