//! The one search for a program.

use std::ffi::OsStr;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};

/// Whether `path` is a file, symlinks followed, with an execute bit.
#[must_use]
pub fn is_executable(path: &Path) -> bool {
    path.metadata()
        .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
}

/// The first executable `name` in the folders of `path` (a `PATH` value). A name with a `/` is checked as it stands.
/// An empty folder is skipped, so the current folder is searched only when `path` names it.
#[must_use]
pub fn find_program(name: &str, path: impl AsRef<OsStr>) -> Option<PathBuf> {
    if name.contains('/') {
        return Some(PathBuf::from(name)).filter(|file| is_executable(file));
    }

    folders(path.as_ref())
        .map(|folder| folder.join(name))
        .find(|file| is_executable(file))
}

fn folders(path: &OsStr) -> impl Iterator<Item = PathBuf> {
    std::env::split_paths(path).filter(|folder| !folder.as_os_str().is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    #[test]
    fn empty_entries_are_not_the_current_folder() {
        let found: Vec<PathBuf> = folders(OsStr::new("::/bin:")).collect();

        assert_eq!(found, [PathBuf::from("/bin")]);
    }

    #[rstest]
    #[case::first_folder("tool", "{a}:{b}", Some("a/tool"))]
    #[case::skips_a_plain_file("later", "{a}:{b}", Some("b/later"))]
    #[case::skips_a_folder("folder", "{a}:{b}", Some("b/folder"))]
    #[case::plain_file_only("plain", "{a}:{b}", None)]
    #[case::missing("absent", "{a}:{b}", None)]
    #[case::no_folders("tool", "", None)]
    #[case::path_name("{a}/tool", "", Some("a/tool"))]
    #[case::path_name_of_a_plain_file("{a}/plain", "{a}", None)]
    fn finds_only_what_can_run(
        #[case] name: &str,
        #[case] path: &str,
        #[case] want: Option<&str>,
    ) -> std::io::Result<()> {
        let root = tempfile::tempdir()?;
        for (file, mode) in [
            ("a/tool", 0o755),
            ("b/tool", 0o755),
            ("a/later", 0o644),
            ("b/later", 0o755),
            ("a/plain", 0o644),
            ("b/folder", 0o755),
        ] {
            let file = root.path().join(file);
            std::fs::create_dir_all(file.parent().unwrap_or_else(|| root.path()))?;
            std::fs::write(&file, "")?;
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(mode))?;
        }
        std::fs::create_dir_all(root.path().join("a/folder"))?;
        let fill = |text: &str| {
            ["a", "b"].iter().fold(text.to_owned(), |text, folder| {
                let full = root.path().join(folder).display().to_string();
                text.replace(&format!("{{{folder}}}"), &full)
            })
        };

        let found = find_program(&fill(name), fill(path));

        assert_eq!(found, want.map(|file| root.path().join(file)));
        Ok(())
    }
}
