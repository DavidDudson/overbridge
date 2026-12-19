//! The env that sends an agent's git hooks through its workspace's hooks folder (`agentGitEnv` in `src/git-hook.ts`, with
//! `hooksPathEnv`, `withoutHooksPath` and `hookScript` of `src/pre-commit.ts`), and the scratch folder env (`scratchEnv` in `src/paths.ts`).
//!
//! An agent's git runs every hook through `<scratch>/git-hooks` (`core.hooksPath`, set only in the agent's env), whose scripts
//! forward to the repo's own hook. `overbridge git-hook` (`src/git-hook.ts`) skips a pre-commit hook that `pre-commit` in
//! `overbridge.yml` replaces.

use std::collections::BTreeMap;
use std::io::Write as _;
use std::os::unix::fs::{DirBuilderExt as _, PermissionsExt as _};
use std::path::{Path, PathBuf};

use crate::precommit::pre_commit_replacement;

/// A process environment.
pub type Env = BTreeMap<String, String>;

/// One `git -C <dir> <args>` run with the env it is given: its trimmed stdout, or none when git fails.
pub type GitIn<'run> = &'run dyn Fn(&Env, &Path, &[&str]) -> Option<String>;

/// Whose hooks folder and which overbridge command the agent's git hooks use.
#[derive(Debug, Clone, Copy)]
pub struct GitSite<'site> {
    pub root: &'site Path,
    pub ws: &'site str,
    /// The command that runs overbridge, which the forwarding scripts call.
    pub own: &'site [String],
}

/// The hooks the agent's hooks folder forwards to the repo's own: the client-side hooks husky installs. Server-side hooks never
/// run in a worktree, and `reference-transaction` and `post-index-change` fire on every ref and index update, so they are left out.
const GIT_HOOKS: [&str; 14] = [
    "applypatch-msg",
    "pre-applypatch",
    "post-applypatch",
    "pre-commit",
    "pre-merge-commit",
    "prepare-commit-msg",
    "commit-msg",
    "post-commit",
    "pre-rebase",
    "post-checkout",
    "post-merge",
    "pre-push",
    "pre-auto-gc",
    "post-rewrite",
];

/// A key git ignores, written over each of our entries, so the indexes after it still line up.
const INERT_KEY: &str = "overbridge.unused";

/// What `pre-commit` in a repo's `overbridge.yml` says about the worktree at `dir`.
#[derive(Debug, Clone, Copy)]
pub struct PreCommit<'config> {
    pub dir: &'config Path,
    pub skip: bool,
    pub run: Option<&'config str>,
}

/// Workspace `ws`'s scratch folder in the meta dir: the agent's `TMPDIR`, which the guard lets it read and write.
fn ws_tmp_path(root: &Path, ws: &str) -> PathBuf {
    root.join(".overbridge").join("tmp").join(ws)
}

/// The agent's hooks folder: inside its scratch folder, so removing the workspace removes it.
fn git_hooks_dir(scratch: &Path) -> PathBuf {
    scratch.join("git-hooks")
}

/// `dir` and any missing parents, created private (0700).
fn ensure_private(dir: &Path) -> std::io::Result<()> {
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
}

/// The env entries that point the workspace's temp files at its scratch folder, which is created when missing.
///
/// # Errors
/// The folder cannot be created.
pub fn scratch_env(root: &Path, ws: &str) -> std::io::Result<Env> {
    let scratch = ws_tmp_path(root, ws);
    ensure_private(&scratch)?;
    let dir = scratch.display().to_string();

    Ok(Env::from([
        ("TMPDIR".to_owned(), dir.clone()),
        ("CLAUDE_CODE_TMPDIR".to_owned(), dir),
    ]))
}

/// Whether `arg` needs no quoting for a POSIX shell.
fn plain(arg: &str) -> bool {
    !arg.is_empty()
        && arg.chars().all(|ch| {
            ch.is_ascii_alphanumeric()
                || matches!(
                    ch,
                    '_' | '@' | '%' | '+' | '=' | ':' | ',' | '.' | '/' | '-'
                )
        })
}

/// `arg` as one POSIX shell word.
fn shell_quote(arg: &str) -> String {
    if plain(arg) {
        arg.to_owned()
    } else {
        format!("'{}'", arg.replace('\'', "'\\''"))
    }
}

/// How many `GIT_CONFIG_*` entries `env` holds: its `GIT_CONFIG_COUNT`, or 0 when that is not a whole number (git itself reads no other).
fn count_of(env: &Env) -> usize {
    let Some(text) = env.get("GIT_CONFIG_COUNT") else {
        return 0;
    };

    text.trim().parse::<usize>().unwrap_or(0)
}

/// The `GIT_CONFIG_*` indexes in `env` that set `core.hooksPath` to `dir`.
fn entries_for(env: &Env, dir: &str) -> Vec<usize> {
    (0..count_of(env))
        .filter(|index| {
            env.get(&format!("GIT_CONFIG_KEY_{index}"))
                .map(String::as_str)
                == Some("core.hooksPath")
                && env
                    .get(&format!("GIT_CONFIG_VALUE_{index}"))
                    .map(String::as_str)
                    == Some(dir)
        })
        .collect()
}

/// The env entries that set `core.hooksPath` to `dir`, after any `GIT_CONFIG_*` entries already in `env`; none when `env` already sets it.
fn hooks_path_env(env: &Env, dir: &str) -> Env {
    let at = count_of(env);

    if !entries_for(env, dir).is_empty() {
        return Env::new();
    }

    Env::from([
        (
            "GIT_CONFIG_COUNT".to_owned(),
            at.saturating_add(1).to_string(),
        ),
        (format!("GIT_CONFIG_KEY_{at}"), "core.hooksPath".to_owned()),
        (format!("GIT_CONFIG_VALUE_{at}"), dir.to_owned()),
    ])
}

/// `env` with every `core.hooksPath` entry that points at `dir` made inert, so the repo's own hook, and the git it runs, see the repo's config.
pub(crate) fn without_hooks_path(env: &Env, dir: &str) -> Env {
    let mut clean = env.clone();

    for index in entries_for(env, dir) {
        clean.insert(format!("GIT_CONFIG_KEY_{index}"), INERT_KEY.to_owned());
    }

    clean
}

/// The script git runs for `hook` in the agent's hooks folder `dir`. When the overbridge that wrote it is gone (an upgrade or a
/// removed dev checkout), it runs the repo's own hook instead, so a commit never fails on a missing binary.
fn hook_script(own: &[String], dir: &str, hook: &str) -> String {
    let present: Vec<String> = own
        .iter()
        .enumerate()
        .filter_map(|(index, part)| {
            if index == 0 {
                Some(format!("[ -x {} ]", shell_quote(part)))
            } else {
                part.starts_with('/')
                    .then(|| format!("[ -e {} ]", shell_quote(part)))
            }
        })
        .collect();
    let command: Vec<String> = own
        .iter()
        .map(String::as_str)
        .chain(["git-hook", "--dir", dir, hook])
        .map(shell_quote)
        .collect();
    let quoted = shell_quote(dir);

    [
        "#!/bin/sh".to_owned(),
        format!(
            "if {}; then exec {} \"$@\"; fi",
            present.join(" && "),
            command.join(" ")
        ),
        "d=$(GIT_CONFIG_COUNT=0 git config --path core.hooksPath) || d=".to_owned(),
        "[ -n \"$d\" ] || d=\"$(git rev-parse --git-common-dir)/hooks\"".to_owned(),
        format!(
            "if [ \"$d\" != {quoted} ] && [ -x \"$d/{hook}\" ]; then exec \"$d/{hook}\" \"$@\"; fi"
        ),
        "exit 0".to_owned(),
        String::new(),
    ]
    .join("\n")
}

/// Write the forwarding scripts into `dir`, rewriting only those whose text changed.
fn ensure_git_hooks(dir: &Path, own: &[String]) -> std::io::Result<()> {
    ensure_private(dir)?;
    let name = dir.display().to_string();

    for hook in GIT_HOOKS {
        let path = dir.join(hook);
        let text = hook_script(own, &name, hook);

        if std::fs::read_to_string(&path).ok().as_deref() != Some(text.as_str()) {
            let mut file = std::fs::File::create(&path)?;
            file.write_all(text.as_bytes())?;
        }

        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))?;
    }

    Ok(())
}

/// The env entries that send the agent's git hooks through its hooks folder, or none when no repo in `repos` has a pre-commit
/// hook to replace, so `pre-commit.skip: false` leaves git alone.
///
/// `git` runs one git call with the env it is given.
///
/// # Errors
/// The hooks folder or its scripts cannot be written.
pub fn agent_git_env(
    site: &GitSite<'_>,
    env: &Env,
    repos: &[PreCommit<'_>],
    git: GitIn<'_>,
) -> std::io::Result<Env> {
    let dir = git_hooks_dir(&ws_tmp_path(site.root, site.ws));
    let name = dir.display().to_string();
    let clean = without_hooks_path(env, &name);
    let in_clean = |cwd: &Path, args: &[&str]| git(&clean, cwd, args);

    if !repos
        .iter()
        .any(|repo| pre_commit_replacement(repo.dir, repo.skip, repo.run, &in_clean).is_some())
    {
        return Ok(Env::new());
    }

    ensure_git_hooks(&dir, site.own)?;

    Ok(hooks_path_env(env, &name))
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use serde_json::{Value, json};

    use super::*;

    const GOLDEN: &str = include_str!("../tests/golden/git-env.json");
    const FRAMEWORK: &str = "#!/usr/bin/env bash\n# File generated by pre-commit: https://pre-commit.com\nINSTALL_PYTHON=/usr/bin/python3\n";

    fn golden() -> Value {
        serde_json::from_str(GOLDEN).expect("golden is JSON")
    }

    fn env_of(pairs: &[(&str, &str)]) -> Env {
        pairs
            .iter()
            .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
            .collect()
    }

    fn json_of(env: &Env, root: &Path) -> Value {
        let text = serde_json::to_string(env).expect("env is JSON");

        serde_json::from_str(&text.replace(&root.display().to_string(), "@ROOT@")).expect("JSON")
    }

    struct World {
        root: tempfile::TempDir,
        base: Env,
    }

    impl World {
        fn new() -> Self {
            let root = tempfile::tempdir().expect("tmp");
            let base = env_of(&[
                ("PATH", &std::env::var("PATH").unwrap_or_default()),
                ("HOME", &root.path().display().to_string()),
                ("GIT_CONFIG_GLOBAL", "/dev/null"),
                ("GIT_CONFIG_NOSYSTEM", "1"),
            ]);

            Self { root, base }
        }

        fn repo(&self, name: &str, hook: Option<&str>) -> PathBuf {
            use std::os::unix::fs::PermissionsExt as _;

            let dir = self.root.path().join(name);
            std::fs::create_dir_all(&dir).expect("repo dir");
            let init = std::process::Command::new("git")
                .args(["init", "-q"])
                .arg(&dir)
                .env_clear()
                .envs(&self.base)
                .status()
                .expect("git");
            assert!(init.success());

            if let Some(text) = hook {
                let file = dir.join(".git/hooks/pre-commit");
                std::fs::write(&file, text).expect("hook");
                std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755))
                    .expect("mode");
            }

            dir
        }

        fn scratch(&self) -> PathBuf {
            ws_tmp_path(self.root.path(), "w1")
        }

        fn agent(&self, env: &Env, repos: &[PreCommit<'_>]) -> Value {
            let own = ["/usr/bin/ob".to_owned()];
            let site = GitSite {
                root: self.root.path(),
                ws: "w1",
                own: &own,
            };
            let got = agent_git_env(&site, env, repos, &git).expect("env");

            json_of(&got, self.root.path())
        }
    }

    fn check(skip: bool, dir: &Path) -> PreCommit<'_> {
        PreCommit {
            dir,
            skip,
            run: None,
        }
    }

    #[test]
    fn the_hooks_env_is_what_the_typescript_built() {
        let world = World::new();
        let hooked = world.repo("with-hook", Some(FRAMEWORK));
        let plain = world.repo("no-hook", None);
        let want = golden();
        let own = PreCommit {
            dir: &plain,
            skip: true,
            run: Some("make lint"),
        };
        let hooks = world.scratch().join("git-hooks").display().to_string();
        let appends = env_of(&[
            ("GIT_CONFIG_COUNT", "2"),
            ("GIT_CONFIG_KEY_0", "a.b"),
            ("GIT_CONFIG_VALUE_0", "1"),
            ("GIT_CONFIG_KEY_1", "c.d"),
            ("GIT_CONFIG_VALUE_1", "2"),
        ]);
        let already = env_of(&[
            ("GIT_CONFIG_COUNT", "1"),
            ("GIT_CONFIG_KEY_0", "core.hooksPath"),
            ("GIT_CONFIG_VALUE_0", &hooks),
        ]);
        let mut with_appends = world.base.clone();
        with_appends.extend(appends);
        let mut with_already = world.base.clone();
        with_already.extend(already);

        assert_eq!(
            world.agent(&world.base, &[check(true, &hooked)]),
            want["agent"]["skip"]
        );
        let scripts: Value = std::fs::read_dir(world.scratch().join("git-hooks"))
            .expect("hooks folder")
            .map(|entry| {
                use std::os::unix::fs::PermissionsExt as _;
                let path = entry.expect("entry").path();
                let mode = std::fs::metadata(&path).expect("meta").permissions().mode() & 0o777;
                let text = std::fs::read_to_string(&path)
                    .expect("script")
                    .replace(&world.root.path().display().to_string(), "@ROOT@");

                (
                    path.file_name()
                        .expect("name")
                        .to_string_lossy()
                        .into_owned(),
                    json!([text, format!("{mode:o}")]),
                )
            })
            .collect::<serde_json::Map<_, _>>()
            .into();
        assert_eq!(scripts, want["scripts"]);
        assert_eq!(
            world.agent(
                &world.base,
                &[
                    own,
                    PreCommit {
                        dir: &hooked,
                        skip: true,
                        run: Some("make lint")
                    }
                ]
            ),
            want["agent"]["run-configured"]
        );
        assert_eq!(
            world.agent(&world.base, &[check(false, &hooked)]),
            want["agent"]["keep"]
        );
        assert_eq!(
            world.agent(&world.base, &[check(true, &plain)]),
            want["agent"]["no-hook"]
        );
        assert_eq!(world.agent(&world.base, &[]), want["agent"]["none"]);
        assert_eq!(
            world.agent(&with_appends, &[check(true, &hooked)]),
            want["agent"]["appends"]
        );
        std::fs::remove_dir_all(world.scratch().join("git-hooks")).expect("hooks folder");
        assert_eq!(
            world.agent(&with_already, &[check(true, &hooked)]),
            want["agent"]["already-set"]
        );
        assert!(world.scratch().join("git-hooks/pre-commit").exists());
    }

    #[test]
    fn the_pure_pieces_are_what_the_typescript_built() {
        let want = &golden()["pure"];
        let own = ["/usr/bin/bun".to_owned(), "/opt/ob dir/cli.ts".to_owned()];
        let envs = [
            ("empty", env_of(&[])),
            (
                "two",
                env_of(&[
                    ("GIT_CONFIG_COUNT", "2"),
                    ("GIT_CONFIG_KEY_0", "a.b"),
                    ("GIT_CONFIG_VALUE_0", "1"),
                    ("GIT_CONFIG_KEY_1", "core.hooksPath"),
                    ("GIT_CONFIG_VALUE_1", "/x/git-hooks"),
                ]),
            ),
            ("junk", env_of(&[("GIT_CONFIG_COUNT", "abc")])),
            ("negative", env_of(&[("GIT_CONFIG_COUNT", "-1")])),
            ("fractional", env_of(&[("GIT_CONFIG_COUNT", "1.5")])),
            (
                "other",
                env_of(&[
                    ("GIT_CONFIG_COUNT", "1"),
                    ("GIT_CONFIG_KEY_0", "core.hooksPath"),
                    ("GIT_CONFIG_VALUE_0", "/elsewhere"),
                ]),
            ),
        ];

        assert_eq!(
            json!(hook_script(&own, "/x/git-hooks", "pre-commit")),
            want["script"]
        );
        assert_eq!(
            json!(hook_script(
                &["/usr/bin/ob".to_owned()],
                "/x/git-hooks",
                "pre-push"
            )),
            want["scriptPlain"]
        );

        for (name, env) in &envs {
            let root = Path::new("/nowhere");
            assert_eq!(
                json_of(&hooks_path_env(env, "/x/git-hooks"), root),
                want["hooksPathEnv"][name],
                "hooks_path_env {name}"
            );
            assert_eq!(
                json_of(&without_hooks_path(env, "/x/git-hooks"), root),
                want["withoutHooksPath"][name],
                "without_hooks_path {name}"
            );
        }
    }

    #[test]
    fn quoting_is_what_the_typescript_built() {
        for pair in golden()["pure"]["quote"].as_array().expect("pairs") {
            let arg = pair[0].as_str().expect("arg");

            assert_eq!(json!(shell_quote(arg)), pair[1], "{arg:?}");
        }
    }

    #[test]
    fn the_scratch_env_names_a_private_folder() {
        use std::os::unix::fs::PermissionsExt as _;

        let root = tempfile::tempdir().expect("tmp");
        let dir = ws_tmp_path(root.path(), "w1");
        let got = scratch_env(root.path(), "w1").expect("env");

        assert_eq!(json_of(&got, root.path()), golden()["scratch"]);
        assert_eq!(
            std::fs::metadata(&dir)
                .expect("folder")
                .permissions()
                .mode()
                & 0o777,
            0o700
        );
    }

    /// `git -C <dir> <args>` with `env` as its whole environment.
    fn git(env: &Env, dir: &Path, args: &[&str]) -> Option<String> {
        let said = std::process::Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .env_clear()
            .envs(env)
            .output()
            .ok()?;

        said.status
            .success()
            .then(|| String::from_utf8_lossy(&said.stdout).trim().to_owned())
    }
}
