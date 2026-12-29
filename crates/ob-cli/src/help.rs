//! `overbridge help`, `-h`, `--help` and a bare `overbridge`: the command list and the external subcommands on `PATH`.

use std::path::PathBuf;

/// The command list; the golden case reads the same file.
const HELP: &str = include_str!("../tests/golden/help.txt");

/// The list from the next major release, which also runs no external subcommand.
const HELP_NEXT: &str = include_str!("../tests/golden/help-next.txt");

const EXTERNAL_PREFIX: &str = "overbridge-";

/// The help text: the command list, then the `overbridge-<name>` executables found on `path`.
#[must_use]
pub fn text(path: &str, next_major: bool) -> String {
    if next_major {
        return HELP_NEXT.to_owned();
    }

    let names = external_names(path);
    let mut out = HELP.to_owned();

    if !names.is_empty() {
        out.push_str("\nExternal (overbridge-<name> on PATH)\n");
        for count in names {
            out.push_str("  overbridge ");
            out.push_str(&count);
            out.push('\n');
        }
    }

    out
}

/// An external subcommand name: lower-case letters, digits and `-`, not starting with `-`.
fn valid(name: &str) -> bool {
    let mut chars = name.chars();

    chars
        .next()
        .is_some_and(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit())
        && chars.all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '-')
}

/// The executable behind `overbridge <name>`: the first `overbridge-<name>` on `path` that is a file with an execute bit.
/// From the next major release there is none.
#[must_use]
pub fn external_command(name: &str, path: &str, next_major: bool) -> Option<PathBuf> {
    if next_major || !valid(name) {
        return None;
    }

    ob_spawn::find_program(&format!("{EXTERNAL_PREFIX}{name}"), path)
}

/// What `overbridge <name>` says for a name that is neither built in nor an external: the refusal, then the help.
#[must_use]
pub fn unknown(name: &str, path: &str, next_major: bool) -> String {
    format!("unknown command '{name}'\n\n{}", text(path, next_major))
}

/// The names of every external subcommand on `path`, sorted and unique.
fn external_names(path: &str) -> Vec<String> {
    let mut names = std::collections::BTreeSet::new();

    for dir in path.split(':').filter(|data| !data.is_empty()) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            continue;
        };

        for entry in entries.flatten() {
            let file = entry.file_name();
            let Some(name) = file
                .to_str()
                .and_then(|func| func.strip_prefix(EXTERNAL_PREFIX))
            else {
                continue;
            };

            if valid(name) && ob_spawn::is_executable(&entry.path()) {
                names.insert(name.to_owned());
            }
        }
    }

    names.into_iter().collect()
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt as _;

    use super::*;

    #[test]
    fn lists_executables_with_the_prefix_sorted() {
        let dir = tempfile::tempdir().unwrap();

        for (name, mode) in [
            ("overbridge-zed", 0o755),
            ("overbridge-alpha", 0o755),
            ("overbridge-plain", 0o644),
            ("overbridge-Bad", 0o755),
            ("other", 0o755),
        ] {
            let file = dir.path().join(name);
            std::fs::write(&file, "").unwrap();
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(mode)).unwrap();
        }

        let text = text(dir.path().to_str().unwrap(), false);

        assert_eq!(
            text.strip_prefix(HELP).unwrap(),
            "\nExternal (overbridge-<name> on PATH)\n  overbridge alpha\n  overbridge zed\n"
        );
    }

    #[test]
    fn finds_the_first_executable_on_path_and_refuses_bad_names() {
        let (first, second) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());

        for (dir, name, mode) in [
            (&first, "overbridge-hello", 0o644),
            (&second, "overbridge-hello", 0o755),
            (&first, "overbridge-Bad", 0o755),
        ] {
            let file = dir.path().join(name);
            std::fs::write(&file, "").unwrap();
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(mode)).unwrap();
        }

        let path = format!("{}::{}", first.path().display(), second.path().display());

        assert_eq!(
            external_command("hello", &path, false),
            Some(second.path().join("overbridge-hello"))
        );
        assert_eq!(external_command("Bad", &path, false), None);
        assert_eq!(external_command("-x", &path, false), None);
        assert_eq!(external_command("absent", &path, false), None);
        assert_eq!(external_command("hello", &path, true), None);
    }

    #[test]
    fn an_unknown_command_is_refused_before_the_help() {
        assert_eq!(
            unknown("nope", "", false),
            format!("unknown command 'nope'\n\n{HELP}")
        );
    }

    #[test]
    fn prints_the_list_alone_without_externals() {
        assert_eq!(text("", false), HELP);
    }
}
