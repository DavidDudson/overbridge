//! `overbridge help`, `-h`, `--help` and a bare `overbridge`: the command list and the external subcommands on `PATH`
//! (`src/main.ts` `HELP`, `src/external.ts` `externalHelp`).

use std::os::unix::fs::PermissionsExt as _;
use std::path::Path;

/// The command list as TypeScript printed it (`tests/golden/help.txt` is this file and the golden case).
const HELP: &str = include_str!("../tests/golden/help.txt");

const EXTERNAL_PREFIX: &str = "overbridge-";

/// The help text: the command list, then the `overbridge-<name>` executables found on `path`.
#[must_use]
pub fn text(path: &str) -> String {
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

/// A name `externalCommands` accepts: lower-case letters, digits and `-`, not starting with `-`.
fn valid(name: &str) -> bool {
    let mut chars = name.chars();

    chars
        .next()
        .is_some_and(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit())
        && chars.all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '-')
}

fn is_executable_file(file: &Path) -> bool {
    std::fs::metadata(file).is_ok_and(|msg| msg.is_file() && msg.permissions().mode() & 0o111 != 0)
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

            if valid(name) && is_executable_file(&entry.path()) {
                names.insert(name.to_owned());
            }
        }
    }

    names.into_iter().collect()
}

#[cfg(test)]
mod tests {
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

        let text = text(dir.path().to_str().unwrap());

        assert_eq!(
            text.strip_prefix(HELP).unwrap(),
            "\nExternal (overbridge-<name> on PATH)\n  overbridge alpha\n  overbridge zed\n"
        );
    }

    #[test]
    fn prints_the_list_alone_without_externals() {
        assert_eq!(text(""), HELP);
    }
}
