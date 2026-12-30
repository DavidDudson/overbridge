//! The files that shape a diff and sit outside the watched folders: git's config, excludes and attributes. They are
//! few, so each read looks at them again.

use std::collections::BTreeSet;
use std::os::unix::fs::MetadataExt as _;
use std::path::{Path, PathBuf};

use crate::runner::Git;

/// Device, inode, size and write time; `None` where there is no file. A config that links into a store changes its
/// inode and keeps its write time.
type Look = Option<(u64, u64, u64, i64, i64)>;

#[derive(Debug)]
pub(super) struct Outside(Vec<(PathBuf, Look)>);

impl Outside {
    pub(super) fn read(git: &impl Git, root: &Path) -> Option<Self> {
        let listed = git
            .run(root, &["config", "--list", "--show-origin", "-z"], "")
            .ok()?;
        let home = std::env::var_os("HOME").map(PathBuf::from);
        // git takes an empty one as unset
        let config_home = std::env::var_os("XDG_CONFIG_HOME")
            .filter(|dir| !dir.is_empty())
            .map(PathBuf::from)
            .or_else(|| home.as_ref().map(|home| home.join(".config")));
        let expand = |named: &str| match (named.strip_prefix("~/"), &home) {
            (Some(rest), Some(home)) => home.join(rest),
            _ => root.join(named),
        };
        // an origin, then its key and value
        let mut files: BTreeSet<PathBuf> = BTreeSet::new();
        let mut fields = listed.split_terminator('\0');
        while let (Some(origin), Some(entry)) = (fields.next(), fields.next()) {
            if let Some(file) = origin.strip_prefix("file:") {
                files.insert(root.join(file));
            }
            if let Some((key, value)) = entry.split_once('\n')
                && matches!(key, "core.excludesfile" | "core.attributesfile")
            {
                files.insert(expand(value));
            }
        }
        // the ones git reads once they appear
        files.extend(home.map(|home| home.join(".gitconfig")));
        files.extend(config_home.iter().flat_map(|dir| {
            ["config", "ignore", "attributes"].map(|name| dir.join("git").join(name))
        }));
        files.insert(PathBuf::from("/etc/gitconfig"));
        Some(Self(
            files
                .into_iter()
                .map(|file| {
                    let look = look(&file);
                    (file, look)
                })
                .collect(),
        ))
    }

    pub(super) fn moved(&self) -> bool {
        self.0.iter().any(|(file, was)| look(file) != *was)
    }
}

fn look(file: &Path) -> Look {
    let found = std::fs::metadata(file).ok()?;
    Some((
        found.dev(),
        found.ino(),
        found.len(),
        found.mtime(),
        found.mtime_nsec(),
    ))
}
