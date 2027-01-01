use ob_provider::Registry;
use ob_shellview::Vocabulary;
use std::cell::RefCell;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

use ob_env::Env;
use ob_env::editors::IdeEnv;
use ob_ghcli::{GhCall, GhProcess, GhRunner as _};
use ob_proto::state::AgentLaunch;
use ob_ws::{ScaffoldSite, ScaffoldWorkspace, launch_fault, review_workspace};
use serde_json::{Map, Value};

type Record = Map<String, Value>;

use crate::failure::Failure;
use crate::state::{read_workspace, repo_names};

pub struct Site<'site> {
    pub providers: Registry,
    pub env: &'site Env,
    pub var: &'site dyn Fn(&str) -> Option<String>,
    pub err: &'site mut dyn Write,
}

impl std::fmt::Debug for Site<'_> {
    fn fmt(&self, fmt: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        fmt.debug_struct("Site")
            .field("root", &self.env.root)
            .finish_non_exhaustive()
    }
}

fn text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// The overbridge package for this process: [`ob_env::package_dir`] over the running executable.
pub fn package_dir(var: &dyn Fn(&str) -> Option<String>) -> Option<PathBuf> {
    ob_env::package_dir(var, std::env::current_exe().ok().as_deref())
}

pub fn on_path(name: &str, var: &dyn Fn(&str) -> Option<String>) -> Option<PathBuf> {
    ob_spawn::find_program(name, var("PATH").unwrap_or_default())
}

pub fn non_empty(var: &dyn Fn(&str) -> Option<String>, name: &str) -> Option<String> {
    var(name).filter(|text| !text.is_empty())
}

/// `.claude.json` in `CLAUDE_CONFIG_DIR`, else the home folder.
pub fn claude_config(var: &dyn Fn(&str) -> Option<String>) -> PathBuf {
    let base = non_empty(var, "CLAUDE_CONFIG_DIR")
        .or_else(|| non_empty(var, "HOME"))
        .unwrap_or_default();

    Path::new(&base).join(".claude.json")
}

/// `OVERBRIDGE_SELF` split on spaces, else this executable.
pub fn own_command(var: &dyn Fn(&str) -> Option<String>) -> Vec<String> {
    var("OVERBRIDGE_SELF")
        .filter(|own| !own.is_empty())
        .map_or_else(
            || {
                vec![
                    std::env::current_exe()
                        .map_or_else(|_unknown| "ob".to_owned(), |path| text(&path)),
                ]
            },
            |own| own.split(' ').map(str::to_owned).collect(),
        )
}

pub fn transcript_dir(var: &dyn Fn(&str) -> Option<String>, dir: &str) -> Option<PathBuf> {
    let base = var("CLAUDE_CONFIG_DIR")
        .filter(|configured| !configured.is_empty())
        .map(PathBuf::from)
        .or_else(|| var("HOME").map(|home| Path::new(&home).join(".claude")))?;
    Some(
        base.join("projects")
            .join(ob_fs::claude_project_folder(dir)),
    )
}

pub fn has_transcript(var: &dyn Fn(&str) -> Option<String>, dir: &str) -> bool {
    transcript_dir(var, dir)
        .and_then(|path| std::fs::read_dir(path).ok())
        .is_some_and(|mut entries| {
            entries.any(|entry| {
                entry.is_ok_and(|found| found.file_name().to_string_lossy().ends_with(".jsonl"))
            })
        })
}

/// The first repo's worktree; the workspace folder for none, for a review workspace, or when only it holds transcripts.
pub fn agent_dir(
    env: &Env,
    var: &dyn Fn(&str) -> Option<String>,
    name: &str,
    repos: &[String],
) -> String {
    let home = text(&env.root.join(name));

    // never inside a PR under review: Claude loads the settings and hooks of the folder it starts in
    let first = repos
        .first()
        .filter(|_repo| !review_workspace(&env.root, name));

    match first {
        Some(first) => {
            let repo = text(&env.root.join(name).join(first));
            if !has_transcript(var, &repo) && has_transcript(var, &home) {
                home
            } else {
                repo
            }
        }
        None => home,
    }
}

/// Claude exits at once with "no conversation found" when there is nothing to `--continue`.
pub fn can_resume(
    env: &Env,
    var: &dyn Fn(&str) -> Option<String>,
    ws: &str,
    repos: &[String],
) -> bool {
    has_transcript(var, &agent_dir(env, var, ws, repos))
}

#[derive(Debug)]
pub struct SiteFiles {
    home: PathBuf,
    package: Option<PathBuf>,
    hook_bin: Option<String>,
    claude_config: Option<String>,
    cache_home: Option<String>,
    ide_env: Option<String>,
}

impl SiteFiles {
    pub fn of(var: &dyn Fn(&str) -> Option<String>) -> Self {
        Self {
            home: PathBuf::from(var("HOME").unwrap_or_default()),
            package: package_dir(var),
            hook_bin: var("OVERBRIDGE_HOOK_BIN")
                .filter(|text| !text.is_empty())
                .or_else(|| {
                    on_path("ob-hook", var).map(|path| path.to_string_lossy().into_owned())
                }),
            claude_config: var("CLAUDE_CONFIG_DIR"),
            cache_home: var("XDG_CACHE_HOME"),
            ide_env: IdeEnv {
                overbridge_ide: var("OVERBRIDGE_IDE").as_deref(),
                ide_editor: var("IDE_EDITOR").as_deref(),
                editor: None,
            }
            .named(ob_proc::next_major())
            .map(str::to_owned),
        }
    }

    #[must_use]
    pub fn site<'site>(
        &'site self,
        root: &'site Path,
        start: &'site Path,
        vocabulary: Vocabulary,
    ) -> ScaffoldSite<'site> {
        ScaffoldSite {
            root,
            home: &self.home,
            package: self.package.as_deref().unwrap_or_else(|| Path::new("")),
            agent_dir: start,
            hook_bin: self.hook_bin.as_deref(),
            claude_config: self.claude_config.as_deref(),
            cache_home: self.cache_home.as_deref(),
            ide_env: self.ide_env.as_deref(),
            vocabulary,
        }
    }

    /// The plugins the package holds are then missing.
    #[must_use]
    pub const fn package_warning(&self) -> Option<&'static str> {
        if self.package.is_none() {
            Some(
                "warning: cannot find the overbridge package, so this workspace loads no overbridge plugins. Set OVERBRIDGE_PACKAGE.",
            )
        } else {
            None
        }
    }
}

/// What could not be read is reported on stderr.
///
/// # Errors
/// A [`Failure`] saying why it could not be done.
pub fn scaffold(site: &mut Site<'_>, ws: &str) -> Result<(), Failure> {
    let record = read_workspace(site.env, ws)?;
    let repos = repo_names(&record)?;
    let start = PathBuf::from(agent_dir(site.env, site.var, ws, &repos));
    let files = SiteFiles::of(site.var);
    let warned = RefCell::new(Vec::new());
    let warn = |text: &str| warned.borrow_mut().push(text.to_owned());

    if let Some(text) = files.package_warning() {
        warn(text);
    }
    let at = files.site(&site.env.root, &start, site.env.vocabulary);
    let facts = ScaffoldWorkspace {
        name: ws,
        repos: &repos,
        admin: record.get("admin").is_some_and(|mark| !mark.is_null()),
        local_dir: record.get("localDir").and_then(Value::as_bool) == Some(true),
    };
    read_repo_roles(&site.env.root, ws, &repos, site.env.vocabulary);
    let scaffolded = ob_ws::scaffold(&at, &facts, &warn);

    for line in warned.take() {
        drop(writeln!(site.err, "{line}"));
    }

    scaffolded.map_err(|fault| Failure::say(fault.to_string()))
}

const ROLE_LIMIT: Duration = Duration::from_secs(15);

fn read_repo_roles(root: &Path, ws: &str, repos: &[String], vocabulary: Vocabulary) {
    let wanted = repos
        .iter()
        .filter(|repo| ob_config::wants_repo_role(root, repo, vocabulary));

    for repo in wanted {
        let dir = root.join(ws).join(repo);
        let args = [
            "repo",
            "view",
            "--json",
            "viewerPermission",
            "--jq",
            ".viewerPermission",
        ];
        let role = GhProcess::default()
            .run(&GhCall::new(&args, ROLE_LIMIT).in_dir(&dir))
            .ok()
            .map(|out| out.stdout);
        ob_ws::record_repo_role(root, repo, role.as_deref());
    }
}

/// Warnings are printed before the failure.
///
/// # Errors
/// The trust change was refused.
pub fn trusted<Fault: std::fmt::Display>(
    err: &mut dyn Write,
    change: impl FnOnce(&dyn Fn(&str)) -> Result<(), Fault>,
) -> Result<(), Failure> {
    let warned = RefCell::new(Vec::new());
    let done = change(&|text| warned.borrow_mut().push(text.to_owned()));

    for line in warned.take() {
        drop(writeln!(err, "{line}"));
    }

    done.map_err(|fault| Failure::say(fault.to_string()))
}

/// Empty when the record has no launch.
///
/// # Errors
/// The stored launch has a bad shape.
pub fn current_launch(record: &Record) -> Result<AgentLaunch, Failure> {
    match record.get("launch") {
        None | Some(Value::Null) => Ok(AgentLaunch {
            env: std::collections::BTreeMap::new(),
            args: Vec::new(),
            extra: ob_proto::extra::Extra::default(),
        }),
        Some(stored) => {
            if let Some(fault) = launch_fault(stored) {
                return Err(Failure::say(format!(
                    "state record has a bad launch: {fault}"
                )));
            }

            serde_json::from_value(stored.clone()).map_err(|odd| Failure::say(odd.to_string()))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_that_cannot_run_is_not_on_path() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("tmux"), "").unwrap();

        let found = on_path("tmux", &|_| Some(dir.path().display().to_string()));

        assert_eq!(found, None);
    }

    #[test]
    fn an_explicit_path_is_found_with_no_path_set() {
        let found = on_path("/bin/sh", &|_| None);

        assert_eq!(found, Some(PathBuf::from("/bin/sh")));
    }
}
