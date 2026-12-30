use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// The name Claude Code gives `dir`'s folder under `<config>/projects`: each UTF-16 unit that is not an ASCII letter or digit becomes `-`.
#[must_use]
pub fn claude_project_folder(dir: &str) -> String {
    dir.chars()
        .flat_map(|letter| {
            let kept = letter.is_ascii_alphanumeric();
            std::iter::repeat_n(
                if kept { letter } else { '-' },
                if kept { 1 } else { letter.len_utf16() },
            )
        })
        .collect()
}

fn folders_in(dir: &Path) -> impl Iterator<Item = PathBuf> {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.is_dir())
}

/// A workspace folder and the worktrees in it.
fn project_names(workspace: &Path) -> impl Iterator<Item = String> {
    std::iter::once(workspace.to_path_buf())
        .chain(folders_in(workspace))
        .map(|dir| claude_project_folder(&dir.to_string_lossy()))
}

/// The Claude project folders only the workspace `ws` of `root` maps to. Claude's naming is lossy, so a name another
/// workspace shares is left out.
#[must_use]
pub fn own_claude_projects(root: &Path, ws: &str) -> Vec<String> {
    let own = root.join(ws);
    let others: HashSet<String> = folders_in(root)
        .filter(|path| *path != own)
        .flat_map(|path| project_names(&path).collect::<Vec<_>>())
        .collect();

    project_names(&own)
        .filter(|name| !others.contains(name))
        .collect()
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn a_project_folder_dashes_every_utf16_unit_outside_letters_and_digits() {
        assert_eq!(claude_project_folder("/w/a_b.c/é🎈x"), "-w-a-b-c----x");
    }
}
