//! `overbridge git-hook --dir <folder> <hook>`: an agent's git runs every hook through its workspace's hooks folder
//! (`core.hooksPath`, set only in the agent's env), which forwards each to the repo's own hook.
//!
//! A pre-commit hook that `pre-commit` in `overbridge.yml` replaces is skipped; `pre-push` runs the replacement
//! (`overbridge check --pre-commit`) first, so no push leaves without it.

use std::path::{Path, PathBuf};

use ob_provider::Registry;

use crate::git_env::{Env, without_hooks_path};
use crate::precommit::{pre_commit_replacement, repo_hooks_dir, resolve, runnable};

const SKIPPED_HOOK: &str = "pre-commit";
const PUSH_HOOK: &str = "pre-push";
const USAGE: &str = "usage: overbridge git-hook --dir <folder> <hook> [args...] (git runs this through core.hooksPath)";

#[derive(Debug, Clone)]
pub(crate) struct GitHookSite {
    pub env: Env,
    pub cwd: PathBuf,
    /// An agent runs this git (`OVERBRIDGE_NAME` is set).
    pub in_workspace: bool,
    /// The command that runs overbridge again.
    pub own: Vec<String>,
    pub providers: Registry,
    /// The `pre-push` lines from stdin, read when an agent's push is screened for private information.
    pub pushed: Option<String>,
}

pub(crate) trait GitHookHost {
    /// Trimmed stdout; none when git fails.
    fn git(&self, env: &Env, cwd: &Path, args: &[&str]) -> Option<String>;
    /// `pre-commit.skip` and `pre-commit.run` of the repo at `top`; none when its config does not load.
    fn pre_commit(&self, top: &Path) -> Option<(bool, Option<String>)>;
    /// Runs with exactly `env`, on this process's stdio, or with `stdin` in place of it; returns the exit code.
    fn run(&self, cmd: &[String], cwd: &Path, env: &Env, stdin: Option<&str>) -> i32;
    /// Why the refs of a push to `remote` may not be published.
    fn screen_push(
        &self,
        env: &Env,
        top: &Path,
        remote: [&str; 2],
        refs: &str,
    ) -> Result<(), String>;
    fn say(&self, line: &str);
}

/// Returns the exit code git sees.
pub(crate) fn run_git_hook(args: &[String], site: &GitHookSite, host: &dyn GitHookHost) -> i32 {
    let [flag, ours, hook, rest @ ..] = args else {
        host.say(USAGE);

        return 2;
    };

    if flag != "--dir" || ours.is_empty() || hook.is_empty() {
        host.say(USAGE);

        return 2;
    }
    let env = without_hooks_path(&site.env, ours);
    let git = |cwd: &Path, words: &[&str]| host.git(&env, cwd, words);
    let top = || {
        git(&site.cwd, &["rev-parse", "--show-toplevel"])
            .filter(|text| !text.is_empty())
            .map_or_else(|| site.cwd.clone(), PathBuf::from)
    };

    if let (Some(refs), [remote, url, ..]) = (&site.pushed, rest)
        && let Err(why) = host.screen_push(&env, &top(), [remote, url], refs)
    {
        host.say(&format!("overbridge: the push stopped. {why}"));

        return 1;
    }
    let Some(dir) = repo_hooks_dir(&site.cwd, &git) else {
        return 0;
    };

    if dir == resolve(&site.cwd, Path::new(ours)) {
        return 0;
    }
    let top = top();
    // a config that cannot load leaves every hook as the repo wrote it
    let replacement = if hook == SKIPPED_HOOK || hook == PUSH_HOOK {
        host.pre_commit(&top).and_then(|(skip, run)| {
            pre_commit_replacement(site.providers, &top, skip, run.as_deref(), &git)
        })
    } else {
        None
    };

    if let Some(run) = &replacement {
        if hook == SKIPPED_HOOK {
            if !runnable(&dir.join(hook)) {
                return 0;
            }
            host.say(&format!(
                "overbridge: skipped the {hook} hook on this agent commit. `{run}` runs once before the push (`overbridge check <repo> --pre-commit`)"
            ));

            return 0;
        }

        if site.in_workspace {
            let code = check_before_push(site, host, &env, &top, run);

            if code != 0 {
                return code;
            }
        }
    }
    let path = dir.join(hook);

    if !runnable(&path) {
        return 0;
    }
    let mut cmd = vec![path.display().to_string()];
    cmd.extend(rest.iter().cloned());

    let stdin = site.pushed.as_deref().filter(|_| hook == PUSH_HOOK);

    host.run(&cmd, &site.cwd, &env, stdin)
}

/// Runs the replacement before a push; a failure, or files it changed, stops the push.
fn check_before_push(
    site: &GitHookSite,
    host: &dyn GitHookHost,
    env: &Env,
    top: &Path,
    replacement: &str,
) -> i32 {
    let status = || {
        host.git(env, top, &["status", "--porcelain"])
            .unwrap_or_default()
    };
    let before = status();
    let mut cmd = site.own.clone();
    cmd.extend(["check".to_owned(), "--pre-commit".to_owned()]);
    let code = host.run(&cmd, top, env, None);

    if code != 0 {
        host.say(&format!(
            "overbridge: the push stopped because the pre-commit tools (`{replacement}`) failed. Fix the cause, commit, and push again"
        ));

        return code;
    }

    if status() != before {
        host.say("overbridge: the push stopped because the pre-commit tools changed files. Commit them and push again");

        return 1;
    }

    0
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use pretty_assertions::assert_eq;

    use super::*;

    struct Fake {
        git: Vec<(Vec<String>, Option<String>)>,
        config: Option<(bool, Option<String>)>,
        child: i32,
        said: RefCell<Vec<String>>,
        ran: RefCell<Vec<Vec<String>>>,
        dirty_after: RefCell<bool>,
    }

    impl Fake {
        fn porcelain(&self) -> String {
            let dirty = *self.dirty_after.borrow();

            String::from(if dirty { " M a" } else { "" })
        }
    }

    impl GitHookHost for Fake {
        fn git(&self, _env: &Env, _cwd: &Path, args: &[&str]) -> Option<String> {
            if args == ["status", "--porcelain"] {
                return Some(self.porcelain());
            }
            let want: Vec<String> = args.iter().map(|word| (*word).to_owned()).collect();

            self.git
                .iter()
                .find(|(words, _)| *words == want)
                .and_then(|(_, out)| out.clone())
        }

        fn pre_commit(&self, _top: &Path) -> Option<(bool, Option<String>)> {
            self.config.clone()
        }

        fn screen_push(
            &self,
            _env: &Env,
            _top: &Path,
            remote: [&str; 2],
            refs: &str,
        ) -> Result<(), String> {
            if refs.contains("vault") {
                Err(format!("refused for {}", remote[1]))
            } else {
                Ok(())
            }
        }

        fn run(&self, cmd: &[String], _cwd: &Path, _env: &Env, _stdin: Option<&str>) -> i32 {
            self.ran.borrow_mut().push(cmd.to_vec());
            let changes_files = self.child == 99;
            let is_check = cmd.get(1).is_some_and(|word| word == "check");
            *self.dirty_after.borrow_mut() |= is_check && changes_files;

            if changes_files { 0 } else { self.child }
        }

        fn say(&self, line: &str) {
            self.said.borrow_mut().push(line.to_owned());
        }
    }

    fn words(list: &[&str]) -> Vec<String> {
        list.iter().map(|word| (*word).to_owned()).collect()
    }

    fn site(top: &Path) -> GitHookSite {
        GitHookSite {
            env: Env::new(),
            cwd: top.to_path_buf(),
            in_workspace: true,
            own: words(&["overbridge"]),
            providers: ob_provider::registry![ob_provider_git_hooks::PROVIDER],
            pushed: None,
        }
    }

    fn repo(hooks: &[(&str, &str)]) -> (tempfile::TempDir, Fake) {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().unwrap();
        let hooks_dir = dir.path().join(".git/hooks");
        std::fs::create_dir_all(&hooks_dir).unwrap();
        for (name, text) in hooks {
            let path = hooks_dir.join(name);
            std::fs::write(&path, text).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let top = dir.path().display().to_string();
        let fake = Fake {
            git: vec![
                (words(&["rev-parse", "--show-toplevel"]), Some(top)),
                (words(&["config", "--path", "core.hooksPath"]), None),
                (
                    words(&["rev-parse", "--git-common-dir"]),
                    Some(".git".to_owned()),
                ),
            ],
            config: Some((true, Some("lint-staged --diff={base}...HEAD".to_owned()))),
            child: 0,
            said: RefCell::default(),
            ran: RefCell::default(),
            dirty_after: RefCell::default(),
        };

        (dir, fake)
    }

    #[test]
    fn a_replaced_pre_commit_hook_is_skipped_with_a_note() {
        let (dir, fake) = repo(&[("pre-commit", "#!/bin/sh\nlint-staged\n")]);

        let code = run_git_hook(
            &words(&["--dir", "/ours", "pre-commit"]),
            &site(dir.path()),
            &fake,
        );

        assert_eq!(
            (code, fake.said.take(), fake.ran.take()),
            (
                0,
                vec!["overbridge: skipped the pre-commit hook on this agent commit. `lint-staged --diff={base}...HEAD` runs once before the push (`overbridge check <repo> --pre-commit`)".to_owned()],
                Vec::<Vec<String>>::new()
            )
        );
    }

    #[test]
    fn a_push_runs_the_replacement_first_and_stops_when_it_fails() {
        let (dir, mut fake) = repo(&[
            ("pre-commit", "#!/bin/sh\nlint-staged\n"),
            ("pre-push", "#!/bin/sh\n"),
        ]);
        fake.child = 3;

        let code = run_git_hook(
            &words(&["--dir", "/ours", "pre-push", "origin"]),
            &site(dir.path()),
            &fake,
        );

        assert_eq!(
            (code, fake.said.take(), fake.ran.take()),
            (
                3,
                vec!["overbridge: the push stopped because the pre-commit tools (`lint-staged --diff={base}...HEAD`) failed. Fix the cause, commit, and push again".to_owned()],
                vec![words(&["overbridge", "check", "--pre-commit"])]
            )
        );
    }

    #[test]
    fn a_push_outside_a_workspace_runs_only_the_repo_hook() {
        let (dir, fake) = repo(&[
            ("pre-commit", "#!/bin/sh\nlint-staged\n"),
            ("pre-push", "#!/bin/sh\n"),
        ]);
        let mut human = site(dir.path());
        human.in_workspace = false;

        let code = run_git_hook(&words(&["--dir", "/ours", "pre-push"]), &human, &fake);

        assert_eq!(
            (code, fake.ran.take()),
            (
                0,
                vec![vec![
                    dir.path().join(".git/hooks/pre-push").display().to_string()
                ]]
            )
        );
    }

    #[test]
    fn files_changed_by_the_replacement_stop_the_push() {
        let (dir, mut fake) = repo(&[
            ("pre-commit", "#!/bin/sh\nlint-staged\n"),
            ("pre-push", "#!/bin/sh\n"),
        ]);
        fake.child = 99;

        let code = run_git_hook(
            &words(&["--dir", "/ours", "pre-push"]),
            &site(dir.path()),
            &fake,
        );

        assert_eq!(
            (code, fake.said.take()),
            (1, vec!["overbridge: the push stopped because the pre-commit tools changed files. Commit them and push again".to_owned()])
        );
    }

    #[test]
    fn a_refused_push_runs_no_hook() {
        let (dir, fake) = repo(&[("pre-push", "#!/bin/sh\n")]);
        let pushed = GitHookSite {
            pushed: Some("refs/heads/vault".to_owned()),
            ..site(dir.path())
        };

        let code = run_git_hook(
            &words(&["--dir", "/ours", "pre-push", "origin", "url"]),
            &pushed,
            &fake,
        );

        assert_eq!(
            (code, fake.said.take(), fake.ran.take()),
            (
                1,
                vec!["overbridge: the push stopped. refused for url".to_owned()],
                Vec::<Vec<String>>::new()
            )
        );
    }

    #[test]
    fn an_unreplaced_hook_runs_as_the_repo_wrote_it() {
        let (dir, mut fake) = repo(&[("commit-msg", "#!/bin/sh\n")]);
        fake.child = 4;

        let code = run_git_hook(
            &words(&["--dir", "/ours", "commit-msg", ".git/COMMIT_EDITMSG"]),
            &site(dir.path()),
            &fake,
        );

        assert_eq!(
            (code, fake.ran.take()),
            (
                4,
                vec![vec![
                    dir.path()
                        .join(".git/hooks/commit-msg")
                        .display()
                        .to_string(),
                    ".git/COMMIT_EDITMSG".to_owned()
                ]]
            )
        );
    }

    #[test]
    fn a_missing_hook_and_a_missing_flag_end_quietly_or_with_usage() {
        let (dir, fake) = repo(&[]);

        let none = run_git_hook(
            &words(&["--dir", "/ours", "post-commit"]),
            &site(dir.path()),
            &fake,
        );
        let bad = run_git_hook(&words(&["post-commit"]), &site(dir.path()), &fake);

        assert_eq!((none, bad), (0, 2));
        assert_eq!(fake.said.take(), vec![USAGE.to_owned()]);
    }
}
