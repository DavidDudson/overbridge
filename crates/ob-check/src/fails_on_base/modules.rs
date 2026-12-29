//! The installed packages of the base tree: linked from the worktree, with the repo's own workspace
//! packages pointed at the base tree so the base run never imports branch code.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use super::Error;

/// Where `link` in a base `node_modules` points: at the base tree for a link into the repo's own
/// source, else at what the worktree holds.
fn target(source: &Path, root: &Path, base: &Path) -> PathBuf {
    source
        .read_link()
        .ok()
        .and_then(|_| source.canonicalize().ok())
        .and_then(|real| {
            let inside = real.strip_prefix(root).ok()?;
            let installed = inside.iter().any(|part| part == "node_modules");

            (!installed).then(|| base.join(inside))
        })
        .unwrap_or_else(|| source.to_path_buf())
}

/// Fill `to` with a link for each entry of `from`, going into `@scope` and `.bin` folders.
fn link_entries(from: &Path, to: &Path, root: &Path, base: &Path) -> Result<(), Error> {
    std::fs::create_dir_all(to).map_err(Error::io(to))?;
    for entry in std::fs::read_dir(from).map_err(Error::io(from))? {
        let entry = entry.map_err(Error::io(from))?;
        let (source, link) = (entry.path(), to.join(entry.file_name()));
        let name = entry.file_name();
        let nested = (name.to_string_lossy().starts_with('@') || name == ".bin")
            && entry.file_type().is_ok_and(|kind| kind.is_dir());

        if nested {
            link_entries(&source, &link, root, base)?;
        } else {
            std::os::unix::fs::symlink(target(&source, root, base), &link)
                .map_err(Error::io(&link))?;
        }
    }

    Ok(())
}

/// Give the base tree the `node_modules` folders among the worktree's ignored `paths`.
pub(super) fn link_modules<'a>(
    paths: impl Iterator<Item = &'a str>,
    root: &Path,
    base: &Path,
) -> Result<(), Error> {
    paths
        .map(|path| Path::new(path.trim_end_matches('/')))
        .filter(|path| path.ends_with("node_modules"))
        .filter(|path| base.join(path).parent().is_some_and(Path::is_dir))
        .try_for_each(|path| link_entries(&root.join(path), &base.join(path), root, base))
}

/// `PATH` with the `node_modules/.bin` of `dir` and each folder above it up to `root` in front.
pub(super) fn with_local_bins(dir: &Path, root: &Path, path: &OsString) -> OsString {
    let local = dir
        .ancestors()
        .take_while(|folder| folder.starts_with(root))
        .map(|folder| folder.join("node_modules/.bin"))
        .filter(|bin| bin.is_dir());

    std::env::join_paths(local.chain(std::env::split_paths(path))).unwrap_or_else(|_| path.clone())
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::link_modules;

    #[test]
    fn a_workspace_package_points_into_the_base_tree() {
        let temp = tempfile::tempdir().unwrap();
        let top = temp.path().canonicalize().unwrap();
        let (root, base) = (top.join("repo"), top.join("base"));
        for dir in [
            "packages/own",
            "node_modules/.bin",
            "node_modules/@scope",
            "node_modules/dep",
        ] {
            std::fs::create_dir_all(root.join(dir)).unwrap();
        }
        std::fs::create_dir_all(&base).unwrap();
        std::os::unix::fs::symlink("../../packages/own", root.join("node_modules/@scope/own"))
            .unwrap();

        std::fs::write(root.join("packages/own/cli.js"), "").unwrap();
        std::os::unix::fs::symlink("../@scope/own/cli.js", root.join("node_modules/.bin/own"))
            .unwrap();

        link_modules(["node_modules/"].into_iter(), &root, &base).unwrap();

        let linked = |name: &str| base.join("node_modules").join(name).read_link().unwrap();
        assert_eq!(linked("@scope/own"), base.join("packages/own"));
        assert_eq!(linked(".bin/own"), base.join("packages/own/cli.js"));
        assert_eq!(linked("dep"), root.join("node_modules/dep"));
    }
}
