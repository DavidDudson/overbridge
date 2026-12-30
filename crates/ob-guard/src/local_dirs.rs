//! `guard.local-dirs`: folders below the home folder that only a local-dir workspace may read.
//!
//! The file tools' writes are refused outside the workspace anyway; this adds the read and Bash refusals.

use std::path::{Path, PathBuf};

use ob_proto::hook;

use crate::paths::{expand_in, is_inside, real_path};
use crate::tools::Scope;

/// How a call reaches a path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Reach {
    /// One file.
    File,
    /// A folder and everything below it.
    Search,
    /// A Bash word, which may read or write.
    Shell,
}

#[derive(Debug, Clone, Default)]
pub struct LocalAccess {
    /// `guard.local-dirs`.
    pub dirs: Vec<String>,
    /// The workspace was started with `--local-dir`.
    pub granted: bool,
    /// `CLAUDE_CONFIG_DIR`, else `~/.claude`.
    pub claude_config: PathBuf,
}

/// Why `abs` (symlinks resolved) is off limits to this call. Paths under the root follow the workspace rules instead.
pub(crate) fn refusal(scope: &Scope<'_>, abs: &Path, reach: Reach) -> Option<String> {
    let local = &scope.ctx.local;

    if local.dirs.is_empty() || scope.under_root(abs) {
        return None;
    }
    let listed = local
        .dirs
        .iter()
        .any(|dir| reaches(&scope.expand(dir), abs, reach));

    if !listed
        || own_tool_result(&local.claude_config, abs, || {
            ob_fs::own_claude_projects(&scope.ctx.root, &scope.ctx.ws)
        })
    {
        return None;
    }

    let why = match reach {
        Reach::Shell if local.granted => {
            "read it with the Read, Grep or Glob tool; to write, ask with `overbridge request`"
        }
        Reach::File | Reach::Search if local.granted => return None,
        Reach::File | Reach::Search | Reach::Shell => {
            "only a workspace started with `--local-dir` may read it"
        }
    };

    Some(format!(
        "{} reaches a folder in guard.local-dirs: {why}",
        abs.display()
    ))
}

/// Why the orchestrator tab may not run this call: it is never started with `--local-dir`.
pub(crate) fn tab_refusal(
    input: &hook::Input,
    (home, root): (&Path, &Path),
    dirs: &[String],
    claude_config: &Path,
) -> Option<String> {
    let tool = input.tool_name.as_deref()?;
    let ti = input.tool_input.as_ref()?;
    let field = |key: &str| ti.get(key).and_then(serde_json::Value::as_str);
    let cwd = input.cwd.as_deref().map_or(root, Path::new);
    let reach = match tool {
        "Read" => Reach::File,
        "Grep" | "Glob" | "LS" => Reach::Search,
        "Bash" => Reach::Shell,
        _ => return None,
    };
    let words: Vec<String> = match reach {
        Reach::Shell => field("command")?
            .split_whitespace()
            .map(|word| {
                word.trim_matches(['"', '\'', ';', '|', '&', '(', ')', '<', '>'])
                    .replace("${HOME}", "~")
                    .replace("$HOME", "~")
            })
            .collect(),
        Reach::File | Reach::Search => ["file_path", "path"]
            .iter()
            .filter_map(|key| field(key).map(str::to_owned))
            .chain(
                field("pattern")
                    .filter(|pattern| tool == "Glob" && pattern.starts_with(['~', '/']))
                    .map(glob_base),
            )
            .collect(),
    };
    let dirs: Vec<PathBuf> = dirs.iter().map(|dir| expand_in(home, cwd, dir)).collect();
    let root = real_path(root);

    words
        .iter()
        .filter(|word| !word.is_empty())
        .map(|word| expand_in(home, cwd, word))
        .find(|abs| {
            !is_inside(abs, &root)
                && dirs.iter().any(|dir| reaches(dir, abs, reach))
                && !own_tool_result(claude_config, abs, || {
                    vec![ob_fs::claude_project_folder(&root.to_string_lossy())]
                })
        })
        .map(|abs| {
            format!(
                "{} reaches a folder in guard.local-dirs: only a workspace started with `--local-dir` may read it",
                abs.display()
            )
        })
}

fn reaches(dir: &Path, abs: &Path, reach: Reach) -> bool {
    is_inside(abs, dir)
        || match reach {
            Reach::File => false,
            Reach::Search => is_inside(dir, abs),
            // a bare `/` is too common a shell word to mean a search
            Reach::Shell => {
                (abs.parent().is_some() && is_inside(dir, abs)) || wildcard_reaches(dir, abs)
            }
        }
}

/// Whether the shell could expand a wildcard in `abs` to `dir` or a path in it.
fn wildcard_reaches(dir: &Path, abs: &Path) -> bool {
    let text = abs.to_string_lossy();

    text.find(['*', '?', '[', '{'])
        .and_then(|at| text.get(..at))
        .is_some_and(|fixed| {
            is_inside(Path::new(fixed), dir) || dir.to_string_lossy().starts_with(fixed)
        })
}

/// `<config>/projects/<own project>/<session>/tool-results` or below: saved output of this workspace's own calls.
fn own_tool_result(claude_config: &Path, abs: &Path, own: impl FnOnce() -> Vec<String>) -> bool {
    let projects = real_path(&claude_config.join("projects"));
    let Ok(rest) = abs.strip_prefix(&projects) else {
        return false;
    };
    let mut parts = rest
        .components()
        .map(|part| part.as_os_str().to_string_lossy());
    let (Some(project), Some(_session), Some(kind)) = (parts.next(), parts.next(), parts.next())
    else {
        return false;
    };

    kind == "tool-results" && own().iter().any(|own| own.as_str() == project)
}

/// The fixed folder a Glob pattern starts in: everything before its first wildcard part.
pub(crate) fn glob_base(pattern: &str) -> String {
    let base = pattern
        .split('/')
        .take_while(|part| !part.contains(['*', '?', '[', '{']))
        .collect::<Vec<_>>()
        .join("/");

    if base.is_empty() && pattern.starts_with('/') {
        "/".to_owned()
    } else {
        base
    }
}
