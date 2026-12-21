//! The folders and variables an agent's launch is read from, and the files it is started over.

use std::cell::RefCell;
use std::io::Write;
use std::path::{Path, PathBuf};

use ob_cli::Env;
use ob_proto::state::AgentLaunch;
use ob_ws::{ScaffoldSite, ScaffoldWorkspace, launch_fault};
use serde_json::{Map, Value};

type Record = Map<String, Value>;

use crate::failure::Failure;
use crate::state::{agent_of, read_workspace, repo_names};

/// What a launch reads and says: where it runs, the variables it sees and where its warnings go.
pub struct Site<'site> {
    pub env: &'site Env,
    /// Reads an environment variable.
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

/// `agyTrust`'s settings file when `OVERBRIDGE_AGY_SETTINGS` does not name one, under the home folder.
const AGY_SETTINGS: [&str; 3] = [".gemini", "antigravity-cli", "settings.json"];

fn text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// The overbridge package: `OVERBRIDGE_PACKAGE`, else the folder above the `overbridge` command that holds a plugin marketplace.
pub fn package_dir(var: &dyn Fn(&str) -> Option<String>) -> Option<PathBuf> {
    if let Some(dir) = var("OVERBRIDGE_PACKAGE").filter(|text| !text.is_empty()) {
        return Some(PathBuf::from(dir));
    }
    let program = on_path("overbridge", var)?;
    let real = std::fs::canonicalize(program).ok()?;

    package_above(&real)
}

/// The package folder at or above `binary`: a folder holding `.claude-plugin/marketplace.json`, or its `share/overbridge` (the
/// release archive and the Nix build both lay it out there).
fn package_above(binary: &Path) -> Option<PathBuf> {
    let holds = |dir: &Path| {
        dir.join(".claude-plugin")
            .join("marketplace.json")
            .is_file()
    };

    binary.ancestors().find_map(|dir| {
        if holds(dir) {
            return Some(dir.to_path_buf());
        }
        let shared = dir.join("share").join("overbridge");

        holds(&shared).then_some(shared)
    })
}

/// `name` as a path, or the first executable of that name on `PATH`.
pub fn on_path(name: &str, var: &dyn Fn(&str) -> Option<String>) -> Option<PathBuf> {
    if name.contains('/') {
        return Some(PathBuf::from(name));
    }

    std::env::split_paths(&var("PATH")?)
        .map(|dir| dir.join(name))
        .find(|candidate| candidate.is_file())
}

pub fn non_empty(var: &dyn Fn(&str) -> Option<String>, name: &str) -> Option<String> {
    var(name).filter(|text| !text.is_empty())
}

/// Claude's global config: `.claude.json` in `CLAUDE_CONFIG_DIR`, else the home folder.
pub fn claude_config(var: &dyn Fn(&str) -> Option<String>) -> PathBuf {
    let base = non_empty(var, "CLAUDE_CONFIG_DIR")
        .or_else(|| non_empty(var, "HOME"))
        .unwrap_or_default();

    Path::new(&base).join(".claude.json")
}

/// agy's user settings: `OVERBRIDGE_AGY_SETTINGS`, else the file under the home folder.
pub fn agy_settings(var: &dyn Fn(&str) -> Option<String>) -> PathBuf {
    non_empty(var, "OVERBRIDGE_AGY_SETTINGS").map_or_else(
        || {
            AGY_SETTINGS.iter().fold(
                PathBuf::from(non_empty(var, "HOME").unwrap_or_default()),
                |path, part| path.join(part),
            )
        },
        PathBuf::from,
    )
}

/// The program that runs overbridge in the panes: `OVERBRIDGE_SELF` split on spaces, else this executable.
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

/// The directory Claude keeps transcripts in for sessions started in `dir`.
fn transcript_dir(var: &dyn Fn(&str) -> Option<String>, dir: &str) -> Option<PathBuf> {
    let base = var("CLAUDE_CONFIG_DIR")
        .filter(|configured| !configured.is_empty())
        .map(PathBuf::from)
        .or_else(|| var("HOME").map(|home| Path::new(&home).join(".claude")))?;
    let folder: String = dir
        .chars()
        .flat_map(|letter| {
            let kept = letter.is_ascii_alphanumeric();
            std::iter::repeat_n(
                if kept { letter } else { '-' },
                if kept { 1 } else { letter.len_utf16() },
            )
        })
        .collect();

    Some(base.join("projects").join(folder))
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

/// The folder a workspace's agent starts in: the first repo's worktree, the workspace folder for agy, for none, or
/// when only the workspace folder holds transcripts.
pub fn agent_dir(
    env: &Env,
    var: &dyn Fn(&str) -> Option<String>,
    name: &str,
    repos: &[String],
    agent: &str,
) -> String {
    let home = text(&env.root.join(name));

    match repos.first() {
        Some(first) if agent != "agy" => {
            let repo = text(&env.root.join(name).join(first));
            if !has_transcript(var, &repo) && has_transcript(var, &home) {
                home
            } else {
                repo
            }
        }
        Some(_) | None => home,
    }
}

/// Whether `ws`'s agent has a conversation to `--continue`.
///
/// Agy starts afresh by itself when it has nothing to continue, and Claude
/// exits at once with "no conversation found" when there is none (`canResume` in `src/layout.ts`).
pub fn can_resume(
    env: &Env,
    var: &dyn Fn(&str) -> Option<String>,
    ws: &str,
    repos: &[String],
    agent: &str,
) -> bool {
    agent == "agy" || has_transcript(var, &agent_dir(env, var, ws, repos, agent))
}

/// What `ScaffoldSite` borrows: the folders and variables the agent's files are made from.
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
            ide_env: var("OVERBRIDGE_IDE"),
        }
    }

    /// The site for an agent that starts in `start`.
    #[must_use]
    pub fn site<'site>(&'site self, root: &'site Path, start: &'site Path) -> ScaffoldSite<'site> {
        ScaffoldSite {
            root,
            home: &self.home,
            package: self.package.as_deref().unwrap_or_else(|| Path::new("")),
            agent_dir: start,
            hook_bin: self.hook_bin.as_deref(),
            claude_config: self.claude_config.as_deref(),
            cache_home: self.cache_home.as_deref(),
            ide_env: self.ide_env.as_deref(),
        }
    }

    /// The warning for a package that cannot be found, which the plugins it holds are then missing for.
    #[must_use]
    pub const fn package_warning(&self) -> Option<&'static str> {
        if self.package.is_none() {
            Some(
                "warning: cannot find the overbridge package (set OVERBRIDGE_PACKAGE); this workspace loads no overbridge plugins",
            )
        } else {
            None
        }
    }
}

/// Write the files the agent reads for `ws`; what could not be read is reported on stderr.
///
/// # Errors
///
/// A [`Failure`] saying why it could not be done.
pub fn scaffold(site: &mut Site<'_>, ws: &str) -> Result<(), Failure> {
    let record = read_workspace(site.env, ws)?;
    let repos = repo_names(&record)?;
    let agent = agent_of(&record)?;
    let start = PathBuf::from(agent_dir(site.env, site.var, ws, &repos, &agent));
    let files = SiteFiles::of(site.var);
    let warned = RefCell::new(Vec::new());
    let warn = |text: &str| warned.borrow_mut().push(text.to_owned());

    if let Some(text) = files.package_warning() {
        warn(text);
    }
    let at = files.site(&site.env.root, &start);
    let facts = ScaffoldWorkspace {
        name: ws,
        repos: &repos,
        agy: agent == "agy",
        admin: record.get("admin").is_some_and(|mark| !mark.is_null()),
        zero_comments: record.get("zeroComments").and_then(Value::as_bool),
    };
    let scaffolded = ob_ws::scaffold(&at, &facts, &warn);

    for line in warned.take() {
        drop(writeln!(site.err, "{line}"));
    }

    scaffolded.map_err(|fault| Failure::say(fault.to_string()))
}

/// Print what a trust change warned about, then fail with what it refused.
///
/// # Errors
///
/// A [`Failure`] saying why it could not be done.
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

/// A record's `launch`, or the empty launch for one with none.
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
    use std::fs;
    use std::path::Path;

    use pretty_assertions::assert_eq;

    use super::package_above;

    fn marketplace(dir: &Path) {
        fs::create_dir_all(dir.join(".claude-plugin")).unwrap();
        fs::write(dir.join(".claude-plugin/marketplace.json"), "{}").unwrap();
    }

    #[test]
    fn a_release_archive_finds_its_share_folder_beside_the_binaries() {
        let archive = tempfile::tempdir().unwrap();
        marketplace(&archive.path().join("share/overbridge"));

        assert_eq!(
            package_above(&archive.path().join("ob")),
            Some(archive.path().join("share/overbridge"))
        );
    }

    #[test]
    fn a_folder_holding_the_marketplace_is_the_package() {
        let package = tempfile::tempdir().unwrap();
        marketplace(package.path());

        assert_eq!(
            package_above(&package.path().join("bin/ob")),
            Some(package.path().to_path_buf())
        );
    }

    #[test]
    fn binaries_with_no_package_beside_them_find_none() {
        let bare = tempfile::tempdir().unwrap();
        let inner = bare.path().join("bin");

        assert_eq!(
            package_above(&inner.join("ob")).filter(|found| found.starts_with(bare.path())),
            None
        );
    }
}
