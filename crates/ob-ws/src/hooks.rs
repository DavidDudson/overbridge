use ob_shellview::Vocabulary;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

use ob_config::{ConfigError, Json, load_config_file, load_root_layers};

use ob_config::item_id_of;

use crate::review::review_mark;

/// Characters of a failed hook's output kept for the report.
const OUTPUT_TAIL_CHARS: usize = 400;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hook {
    PostAdd,
    PostCheckout,
    PostPr,
    PreRemove,
    SyncConflict,
}

impl Hook {
    /// Also the value of `OVERBRIDGE_HOOK`.
    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Self::PostAdd => "post-add",
            Self::PostCheckout => "post-checkout",
            Self::PostPr => "post-pr",
            Self::PreRemove => "pre-remove",
            Self::SyncConflict => "sync-conflict",
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct HookContext<'ctx> {
    pub ws: &'ctx str,
    pub repo: &'ctx str,
    pub branch: Option<&'ctx str>,
    pub pr: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Report {
    pub ok: bool,
    /// Command and stderr tail; empty when every hook passed.
    pub detail: String,
}

/// `<repo_dir>/overbridge.yml` with the root layers applied.
///
/// A registered repo's remote owner picks its `owners` layer.
///
/// # Errors
/// An unreadable file, bad YAML or an invalid config.
pub fn repo_config(
    root: &Path,
    repo_dir: &Path,
    repo: &str,
    vocabulary: Vocabulary,
) -> Result<Json, ConfigError> {
    let layers = load_root_layers(&root.join("config.yml"), vocabulary)?;
    let owner = ob_config::registry(root)
        .into_iter()
        .find(|(name, _slug)| name == repo)
        .and_then(|(_name, slug)| slug.split('/').next().map(str::to_owned));

    load_config_file(
        &repo_dir.join("overbridge.yml"),
        Some(repo),
        &layers,
        owner.as_deref(),
    )
}

/// So hook output fits on one sidebar line.
fn one_line(text: &str) -> String {
    let mut out = String::new();
    let mut gap = false;

    for found in text.chars() {
        if found.is_ascii_control() {
            gap = true;
        } else {
            if gap {
                out.push(' ');
                gap = false;
            }
            out.push(found);
        }
    }
    if gap {
        out.push(' ');
    }

    out.trim().to_owned()
}

fn tail(text: &str) -> String {
    let all: Vec<char> = text.chars().collect();

    all.get(all.len().saturating_sub(OUTPUT_TAIL_CHARS)..)
        .unwrap_or_default()
        .iter()
        .collect()
}

#[derive(Clone, Copy, Debug)]
pub struct Site<'site> {
    pub root: &'site Path,
    pub worktree: &'site Path,
    /// As `OVERBRIDGE_SELF`.
    pub own: &'site str,
    pub vocabulary: Vocabulary,
}

/// `log` gets what runs and why one failed, `err` what the hooks print.
pub struct Sinks<'sinks> {
    pub log: &'sinks mut dyn Write,
    pub err: &'sinks mut dyn Write,
}

impl std::fmt::Debug for Sinks<'_> {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("Sinks").finish_non_exhaustive()
    }
}

/// Why no hook runs in `ws`; a damaged state may hide a review workspace, so it skips them too.
fn skip_reason(root: &Path, ws: &str) -> Option<String> {
    review_mark(root, ws).map_or_else(
        |fault| Some(fault.to_string()),
        |review| review.then(|| "review workspace".to_owned()),
    )
}

/// Runs the `hooks.<name>` commands for `ctx.repo` in the site's worktree.
///
/// Each runs with `sh -c`, stdout to stderr, stopping at the first failure. An unreadable config skips the hooks with a
/// log line.
pub fn run(site: &Site<'_>, hook: Hook, ctx: &HookContext<'_>, sinks: &mut Sinks<'_>) -> Report {
    let Site {
        root,
        worktree,
        own,
        vocabulary,
    } = *site;
    let Sinks { log, err } = sinks;
    let name = hook.word();
    let passed = Report {
        ok: true,
        detail: String::new(),
    };
    let config = match repo_config(root, worktree, ctx.repo, vocabulary) {
        Ok(found) => found,
        Err(why) => {
            drop(writeln!(
                log,
                "{name} hooks skipped for {}/{}: {why}",
                ctx.ws, ctx.repo
            ));

            return passed;
        }
    };
    let commands: Vec<&str> = config
        .get("hooks")
        .and_then(|hooks| hooks.get(name))
        .and_then(Json::as_array)
        .map_or_else(Vec::new, |list| {
            list.iter().filter_map(Json::as_str).collect()
        });

    if commands.is_empty() {
        return passed;
    }
    // the commands are the root's, but they run over the PR's files
    if let Some(why) = skip_reason(root, ctx.ws) {
        drop(writeln!(
            log,
            "{name} hooks skipped for {}/{}: {why}",
            ctx.ws, ctx.repo
        ));

        return passed;
    }
    let item = item_id_of(config.get("projectManagement"), ctx.branch);

    for command in commands {
        drop(writeln!(log, "{name} ({}/{}): {command}", ctx.ws, ctx.repo));
        let ran = Command::new("sh")
            .arg("-c")
            .arg(format!("exec 1>&2\n{command}"))
            .current_dir(worktree)
            .env("OVERBRIDGE_HOOK", name)
            .env("OVERBRIDGE_ROOT", root)
            .env("OVERBRIDGE_SELF", own)
            .env("OVERBRIDGE_NAME", ctx.ws)
            .env("OVERBRIDGE_REPO", ctx.repo)
            .env("OVERBRIDGE_BRANCH", ctx.branch.unwrap_or_default())
            .env(
                "OVERBRIDGE_PR",
                ctx.pr.map_or_else(String::new, |number| number.to_string()),
            )
            .env("OVERBRIDGE_ITEM", &item)
            .stdin(Stdio::null())
            .stdout(Stdio::inherit())
            .stderr(Stdio::piped())
            .output();
        let Ok(done) = ran else {
            drop(writeln!(log, "{name} hook failed to start: {command}"));

            return Report {
                ok: false,
                detail: format!(
                    "{} (exit signal)",
                    command.lines().next().unwrap_or_default()
                ),
            };
        };
        let stderr = String::from_utf8_lossy(&done.stderr);
        drop(err.write_all(stderr.as_bytes()));

        if !done.status.success() {
            let code = done.status.code();
            drop(writeln!(
                log,
                "{name} hook failed with exit code {}: {command}",
                code.map_or_else(|| "?".to_owned(), |number| number.to_string())
            ));
            let after = tail(&one_line(&stderr));

            return Report {
                ok: false,
                detail: format!(
                    "{} (exit {}){}",
                    command.lines().next().unwrap_or_default(),
                    code.map_or_else(|| "signal".to_owned(), |number| number.to_string()),
                    if after.is_empty() {
                        String::new()
                    } else {
                        format!(": {after}")
                    }
                ),
            };
        }
    }

    passed
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::{Hook, HookContext, Report, Sinks, Site, one_line, run};

    /// Hooks are root-only config.
    fn repo_with(hooks: &str, repo: &str) -> (tempfile::TempDir, std::path::PathBuf) {
        let root = tempfile::tempdir().unwrap();
        let tree = root.path().join("w1").join("app");
        std::fs::create_dir_all(&tree).unwrap();
        std::fs::write(root.path().join("config.yml"), hooks).unwrap();
        std::fs::write(tree.join("overbridge.yml"), repo).unwrap();

        (root, tree)
    }

    fn ctx() -> HookContext<'static> {
        HookContext {
            ws: "w1",
            repo: "app",
            branch: Some("feat/12-x"),
            pr: Some(3),
        }
    }

    fn go(root: &std::path::Path, tree: &std::path::Path, hook: Hook) -> (Report, String, String) {
        let (mut log, mut err) = (Vec::new(), Vec::new());
        let site = Site {
            root,
            worktree: tree,
            own: "ob --flag",
            vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
        };
        let report = run(
            &site,
            hook,
            &ctx(),
            &mut Sinks {
                log: &mut log,
                err: &mut err,
            },
        );

        (
            report,
            String::from_utf8(log).unwrap(),
            String::from_utf8(err).unwrap(),
        )
    }

    #[test]
    fn the_hook_sees_its_environment_and_stops_at_the_first_failure() {
        let (root, tree) = repo_with(
            concat!(
                "defaults:\n  hooks:\n    post-add:\n",
                "      - 'echo \"$OVERBRIDGE_HOOK $OVERBRIDGE_NAME $OVERBRIDGE_REPO $OVERBRIDGE_BRANCH $OVERBRIDGE_PR [$OVERBRIDGE_ITEM] $OVERBRIDGE_SELF\"'\n",
                "      - 'echo boom; exit 4'\n",
                "      - 'echo never'\n",
            ),
            "project-management: {name: github, project: acme/widget}\n",
        );
        let (report, log, err) = go(root.path(), &tree, Hook::PostAdd);

        assert_eq!(
            report,
            Report {
                ok: false,
                detail: "echo boom; exit 4 (exit 4): boom".to_owned()
            }
        );
        assert_eq!(err, "post-add w1 app feat/12-x 3 [12] ob --flag\nboom\n");
        assert!(
            log.ends_with("post-add hook failed with exit code 4: echo boom; exit 4\n"),
            "{log}"
        );
        assert!(!err.contains("never"));
    }

    #[test]
    fn a_hook_switched_off_does_not_run() {
        let (root, tree) = repo_with(
            "defaults:\n  hooks:\n    post-pr: ['exit 1']\n    enabled: {post-pr: false}\n",
            "",
        );

        let (report, log, _) = go(root.path(), &tree, Hook::PostPr);

        assert_eq!((report.ok, log.as_str()), (true, ""), "{report:?}");
    }

    #[test]
    fn no_hooks_or_another_hook_is_a_pass_and_an_unreadable_config_is_skipped() {
        let (root, tree) = repo_with("defaults:\n  hooks:\n    post-pr: ['exit 1']\n", "");
        assert_eq!(
            go(root.path(), &tree, Hook::PostAdd).0,
            Report {
                ok: true,
                detail: String::new()
            }
        );

        std::fs::write(tree.join("overbridge.yml"), "hooks: [\n").unwrap();
        let (report, log, _err) = go(root.path(), &tree, Hook::PostAdd);

        assert!(report.ok);
        assert!(
            log.starts_with("post-add hooks skipped for w1/app: "),
            "{log}"
        );
    }

    #[test]
    fn a_review_workspace_runs_no_hook() {
        let (root, tree) = repo_with("defaults:\n  hooks:\n    post-checkout: ['exit 1']\n", "");
        std::fs::create_dir_all(root.path().join(".overbridge")).unwrap();
        std::fs::write(
            root.path().join(".overbridge/state.json"),
            r#"{"workspaces":{"w1":{"review":{"pr":3}}}}"#,
        )
        .unwrap();

        let (report, log, _err) = go(root.path(), &tree, Hook::PostCheckout);

        assert!(report.ok);
        assert_eq!(
            log,
            "post-checkout hooks skipped for w1/app: review workspace\n"
        );
    }

    #[test]
    fn output_is_one_line() {
        assert_eq!(
            one_line("\x1b[31mred\x1b[0m\n\n done\n"),
            "[31mred [0m  done"
        );
    }
}
