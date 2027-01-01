use ob_shellview::Vocabulary;
use std::cell::Cell;
use std::io::Write as _;
use std::path::{Component, Path};
use std::process::{Command, Stdio};
use std::time::Duration;

use ob_config::{load_config_file, load_root_layers, load_root_raw};
use ob_git::{GitCall, GitRunError};
use ob_provider::Registry;

use crate::git_env::Env;
use crate::git_hook::{GitHookHost, GitHookSite, run_git_hook};

/// `status --porcelain` of a big tree on a cold cache is the slowest read.
const GIT_LIMIT: Duration = Duration::from_secs(60);

struct Process {
    root: std::path::PathBuf,
    git_limit: Duration,
    vocabulary: Vocabulary,
    /// A read that timed out answers like a failed one, which would pass the hook, so the exit code must not.
    timed_out: Cell<bool>,
}

impl Process {
    const fn new(root: std::path::PathBuf, git_limit: Duration, vocabulary: Vocabulary) -> Self {
        Self {
            root,
            git_limit,
            vocabulary,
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
        let out = GitCall::new()
            .args(args)
            .current_dir(cwd)
            .env_clear()
            .envs(env)
            .env("GIT_OPTIONAL_LOCKS", "0")
            .run(self.git_limit)
            .inspect_err(|err| {
                if matches!(err, GitRunError::TimedOut) {
                    self.timed_out.set(true);
                }
            })
            .ok()?
            .trimmed();

        out.ok.then_some(out.stdout)
    }

    fn pre_commit(&self, top: &Path) -> Option<(bool, Option<String>)> {
        let layers = load_root_layers(&self.root.join("config.yml"), self.vocabulary).ok()?;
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

    fn screen_push(
        &self,
        env: &Env,
        top: &Path,
        remote: [&str; 2],
        refs: &str,
    ) -> Result<(), String> {
        let [name, url] = remote;
        let config =
            load_root_raw(&self.root.join("config.yml")).map_err(|error| error.to_string());

        ob_private::gate::here(&self.root, config, |gate| {
            ob_private::push::check(gate, name, url, refs, &|args| self.git(env, top, args))
        })
        .map_err(|refused| refused.to_string())
    }

    fn run(&self, cmd: &[String], cwd: &Path, env: &Env, stdin: Option<&str>) -> i32 {
        let Some((program, args)) = cmd.split_first() else {
            return 1;
        };

        let mut command = Command::new(program);
        command.args(args).current_dir(cwd).env_clear().envs(env);
        let status = match stdin {
            None => command.status(),
            Some(text) => command.stdin(Stdio::piped()).spawn().and_then(|mut child| {
                if let Some(mut pipe) = child.stdin.take() {
                    // a hook that does not read its input closes the pipe early
                    pipe.write_all(text.as_bytes()).unwrap_or_default();
                }

                child.wait()
            }),
        };

        status.map_or(1, |status| status.code().unwrap_or(1))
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
pub fn git_hook_main(
    args: &[String],
    root: std::path::PathBuf,
    own: Vec<String>,
    providers: Registry,
) -> i32 {
    let in_workspace = std::env::var("OVERBRIDGE_NAME").is_ok_and(|name| !name.is_empty());
    let screened =
        in_workspace && args.get(2).is_some_and(|hook| hook == "pre-push") && ob_proc::next_major();
    let site = GitHookSite {
        env: std::env::vars().collect(),
        cwd: std::env::current_dir().unwrap_or_default(),
        in_workspace,
        own,
        providers,
        // an unreadable stdin screens as no refs, which git never sends for a push that moves something
        pushed: screened.then(|| std::io::read_to_string(std::io::stdin()).unwrap_or_default()),
    };

    let process = Process::new(root, GIT_LIMIT, providers.vocabulary());
    let code = run_git_hook(args, &site, &process);

    process.exit_code(code)
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn a_git_read_past_its_limit_fails_the_hook() {
        let process = Process::new(
            std::path::PathBuf::new(),
            Duration::ZERO,
            ob_provider_all::PROVIDERS.vocabulary(),
        );

        let read = process.git(
            &std::env::vars().collect(),
            Path::new("."),
            &["-c", "alias.wait=!sleep 1", "wait"],
        );

        assert_eq!((read, process.exit_code(0)), (None, 1));
    }
}
