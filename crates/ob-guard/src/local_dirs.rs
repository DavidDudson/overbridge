//! `guard.local-dirs`: folders below the home folder that only a local-dir workspace may read.
//!
//! The file tools' writes are refused outside the workspace anyway; this adds the read and Bash refusals.

use std::path::{Path, PathBuf};

use crate::paths::{is_inside, real_path};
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
    let listed = local.dirs.iter().any(|dir| {
        let dir = scope.expand(dir);
        let above = reach != Reach::File && abs.parent().is_some() && is_inside(&dir, abs);

        is_inside(abs, &dir) || above
    });

    if !listed || own_tool_result(scope, abs) {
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

/// `<config>/projects/<own project>/<session>/tool-results` or below: saved output of this workspace's own calls.
fn own_tool_result(scope: &Scope<'_>, abs: &Path) -> bool {
    let projects = real_path(&scope.ctx.local.claude_config.join("projects"));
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

    kind == "tool-results"
        && ob_fs::own_claude_projects(&scope.ctx.root, &scope.ctx.ws)
            .iter()
            .any(|own| own.as_str() == project)
}

/// The fixed folder a Glob pattern starts in: everything before its first wildcard part.
pub(crate) fn glob_base(pattern: &str) -> String {
    pattern
        .split('/')
        .take_while(|part| !part.contains(['*', '?', '[', '{']))
        .collect::<Vec<_>>()
        .join("/")
}
