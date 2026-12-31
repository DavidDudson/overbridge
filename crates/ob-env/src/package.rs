//! The overbridge package: the folder holding the plugin marketplace, schemas and mods.

use std::path::{Path, PathBuf};

/// `OVERBRIDGE_PACKAGE`, else the package of the running build: above `exe`, else above the `overbridge` on `PATH`.
///
/// A variable naming an installed `share/overbridge` loses to the running build's own package: long-lived processes keep the
/// value they started with, so after an upgrade it names the old install.
pub fn package_dir(var: &dyn Fn(&str) -> Option<String>, exe: Option<&Path>) -> Option<PathBuf> {
    let set = var("OVERBRIDGE_PACKAGE")
        .filter(|text| !text.is_empty())
        .map(PathBuf::from);
    let own = || {
        exe.and_then(package_above).or_else(|| {
            ob_spawn::find_program("overbridge", var("PATH")?).and_then(|file| package_above(&file))
        })
    };

    match set {
        Some(dir) if dir.ends_with("share/overbridge") => own().or(Some(dir)),
        Some(dir) => Some(dir),
        None => own(),
    }
}

/// The package folder at or above `binary`, symlinks resolved: a folder holding `.claude-plugin/marketplace.json`, or its
/// `share/overbridge` (the release archive and the Nix build both lay it out there).
fn package_above(binary: &Path) -> Option<PathBuf> {
    let holds = |dir: &Path| {
        dir.join(".claude-plugin")
            .join("marketplace.json")
            .is_file()
    };
    let real = std::fs::canonicalize(binary).ok()?;

    real.ancestors().find_map(|dir| {
        if holds(dir) {
            return Some(dir.to_path_buf());
        }
        let shared = dir.join("share").join("overbridge");

        holds(&shared)
            .then(|| std::fs::canonicalize(&shared).ok())
            .flatten()
    })
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::symlink;

    use std::os::unix::fs::PermissionsExt as _;

    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::package_dir;

    /// Two installs (`old`, `new`), a `checkout`, a `wrapper` that links `new`'s share and a `bare` binary with no package.
    fn machine() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        for package in ["old/share/overbridge", "new/share/overbridge", "checkout"] {
            let plugins = root.join(package).join(".claude-plugin");
            fs::create_dir_all(&plugins).unwrap();
            fs::write(plugins.join("marketplace.json"), "{}").unwrap();
        }
        for binary in [
            "new/bin/overbridge",
            "wrapper/bin/overbridge",
            "bare/bin/ob",
            "checkout/target/ob",
        ] {
            let file = root.join(binary);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(&file, "").unwrap();
            fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).unwrap();
        }
        fs::create_dir_all(root.join("wrapper/share")).unwrap();
        symlink(
            root.join("new/share/overbridge"),
            root.join("wrapper/share/overbridge"),
        )
        .unwrap();
        dir
    }

    #[rstest]
    #[case::leftover_of_an_old_install(
        Some("old/share/overbridge"),
        "new/bin/overbridge",
        None,
        Some("new/share/overbridge")
    )]
    #[case::leftover_behind_a_wrapper(
        Some("old/share/overbridge"),
        "bare/bin/ob",
        Some("wrapper/bin"),
        Some("new/share/overbridge")
    )]
    #[case::built_in_a_checkout(None, "checkout/target/ob", None, Some("checkout"))]
    #[case::own_package_unset(None, "new/bin/overbridge", None, Some("new/share/overbridge"))]
    #[case::empty_is_unset(Some(""), "new/bin/overbridge", None, Some("new/share/overbridge"))]
    #[case::set_on_purpose(Some("checkout"), "new/bin/overbridge", None, Some("checkout"))]
    #[case::no_own_package(
        Some("old/share/overbridge"),
        "bare/bin/ob",
        None,
        Some("old/share/overbridge")
    )]
    #[case::nothing(None, "bare/bin/ob", None, None)]
    fn picks_the_package(
        #[case] set: Option<&str>,
        #[case] exe: &str,
        #[case] path: Option<&str>,
        #[case] want: Option<&str>,
    ) {
        let dir = machine();
        let root = dir.path().canonicalize().unwrap();
        let at = |part: &str| root.join(part).display().to_string();
        let var = |name: &str| match name {
            "OVERBRIDGE_PACKAGE" => set.map(|part| {
                if part.is_empty() {
                    String::new()
                } else {
                    at(part)
                }
            }),
            "PATH" => path.map(at),
            _ => None,
        };

        let got = package_dir(&var, Some(&root.join(exe)));

        assert_eq!(got, want.map(|part| root.join(part)));
    }
}
