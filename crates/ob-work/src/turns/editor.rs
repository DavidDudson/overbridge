//! Opening a turn in the editor, pure (`src/turn-editor.ts`): which folder, which file to land on, and the commands for each editor,
//! ending in its diff view when it has one that takes two files.

use std::path::{Path, PathBuf};

use super::model::{TurnEntry, TurnFile, dominant_repo};

/// The editors whose command line this knows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Vscode,
    Zed,
    Webstorm,
    Other,
}

/// An editor: its kind and the command with its own leading arguments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Editor {
    pub kind: Kind,
    pub cmd: Vec<String>,
}

/// The folder to open: the repo the turn mostly touched, else `ws_dir`, which holds every repo.
#[must_use]
pub fn folder_for(turn: &TurnEntry, ws_dir: &Path) -> (PathBuf, Option<String>) {
    dominant_repo(&turn.files).map_or_else(
        || (ws_dir.to_path_buf(), None),
        |repo| (ws_dir.join(&repo), Some(repo)),
    )
}

/// The file to land on: the picked one, else the turn's biggest change in the folder's repo (any repo when the folder holds all of
/// them). `exists` filters out files the turn deleted.
#[must_use]
pub fn landing_for<'turn>(
    turn: &'turn TurnEntry,
    repo: Option<&str>,
    picked: Option<&'turn TurnFile>,
    exists: &dyn Fn(&TurnFile) -> bool,
) -> Option<&'turn TurnFile> {
    if let Some(file) = picked.filter(|file| exists(file)) {
        return Some(file);
    }

    turn.files
        .iter()
        .find(|file| repo.is_none_or(|wanted| file.repo == wanted) && exists(file))
}

/// The commands to open `dir`, landing on `file`, then showing the diff against `old` (the file as the turn found it) when it is given.
///
/// Each waits for the one before it, so the folder is open before its diff is asked for.
#[must_use]
pub fn launches_for(
    editor: &Editor,
    dir: &Path,
    file: Option<&Path>,
    old: Option<&Path>,
) -> Vec<Vec<String>> {
    let Some((head, lead)) = editor.cmd.split_first() else {
        return Vec::new();
    };
    let text = |path: &Path| path.to_string_lossy().into_owned();
    let base = |rest: Vec<String>| -> Vec<String> {
        std::iter::once(head.clone())
            .chain(lead.iter().cloned())
            .chain(rest)
            .collect()
    };
    let open = || -> Vec<String> { std::iter::once(text(dir)).chain(file.map(text)).collect() };
    let diff = |lead_flags: &[&str]| -> Option<Vec<String>> {
        let (old, file) = (old?, file?);

        Some(base(
            lead_flags
                .iter()
                .map(|flag| (*flag).to_owned())
                .chain([text(old), text(file)])
                .collect(),
        ))
    };

    match editor.kind {
        Kind::Vscode => {
            let first = file.map_or_else(
                || base(vec![text(dir)]),
                |path| base(vec![text(dir), "--goto".to_owned(), text(path)]),
            );

            std::iter::once(first)
                .chain(diff(&["--reuse-window", "--diff"]))
                .collect()
        }
        Kind::Zed => std::iter::once(base(open()))
            .chain(diff(&["--diff"]))
            .collect(),
        Kind::Webstorm => std::iter::once(base(open()))
            .chain(diff(&["diff"]))
            .collect(),
        Kind::Other => vec![base(open())],
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    fn editor(kind: Kind, cmd: &[&str]) -> Editor {
        Editor {
            kind,
            cmd: cmd.iter().map(|part| (*part).to_owned()).collect(),
        }
    }

    #[rstest]
    #[case::vscode_file_and_diff(Kind::Vscode, "code", true, true, &["code /w/app --goto /w/app/a.rs", "code --reuse-window --diff /t/a.rs /w/app/a.rs"])]
    #[case::vscode_folder_only(Kind::Vscode, "code", false, false, &["code /w/app"])]
    #[case::zed_file_and_diff(Kind::Zed, "zeditor -n", true, true, &["zeditor -n /w/app /w/app/a.rs", "zeditor -n --diff /t/a.rs /w/app/a.rs"])]
    #[case::zed_new_file_has_no_diff(Kind::Zed, "zed", true, false, &["zed /w/app /w/app/a.rs"])]
    #[case::webstorm_diff(Kind::Webstorm, "webstorm", true, true, &["webstorm /w/app /w/app/a.rs", "webstorm diff /t/a.rs /w/app/a.rs"])]
    #[case::other_never_diffs(Kind::Other, "nvim", true, true, &["nvim /w/app /w/app/a.rs"])]
    fn each_editor_gets_its_own_command_line(
        #[case] kind: Kind,
        #[case] cmd: &str,
        #[case] with_file: bool,
        #[case] with_old: bool,
        #[case] want: &[&str],
    ) {
        let file = Path::new("/w/app/a.rs");
        let old = Path::new("/t/a.rs");
        let got: Vec<String> = launches_for(
            &editor(kind, &cmd.split(' ').collect::<Vec<_>>()),
            Path::new("/w/app"),
            with_file.then_some(file),
            with_old.then_some(old),
        )
        .iter()
        .map(|launch| launch.join(" "))
        .collect();

        assert_eq!(got, want, "the commands for {kind:?}");
    }

    #[test]
    fn no_command_opens_nothing() {
        assert_eq!(
            launches_for(&editor(Kind::Other, &[]), Path::new("/w"), None, None),
            Vec::<Vec<String>>::new(),
            "nothing to run"
        );
    }
}
