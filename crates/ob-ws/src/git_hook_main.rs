//! The process side of `run_git_hook`: git, the repo's config, the repo's own hook and stderr.

use std::io::Write as _;
use std::path::{Component, Path};
use std::process::{Command, Stdio};

use ob_config::{load_config_file, load_root_layers};

use crate::git_env::Env;
use crate::git_hook::{GitHookHost, GitHookSite, run_git_hook};

struct Process {
    root: std::path::PathBuf,
}

impl GitHookHost for Process {
    fn git(&self, env: &Env, cwd: &Path, args: &[&str]) -> Option<String> {
        let out = Command::new("git")
            .args(args)
            .current_dir(cwd)
            .env_clear()
            .envs(env)
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .ok()?;

        out.status
            .success()
            .then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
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

/// `repoOf`: the second folder under the root, unless either is hidden.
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

/// Run `overbridge git-hook <args>` on the real process: the exit code git sees. `root` is the workspaces root, `own` the command that runs overbridge.
#[must_use]
pub fn git_hook_main(args: &[String], root: std::path::PathBuf, own: Vec<String>) -> i32 {
    let site = GitHookSite {
        env: std::env::vars().collect(),
        cwd: std::env::current_dir().unwrap_or_default(),
        in_workspace: std::env::var("OVERBRIDGE_NAME").is_ok_and(|name| !name.is_empty()),
        own,
    };

    run_git_hook(args, &site, &Process { root })
}
