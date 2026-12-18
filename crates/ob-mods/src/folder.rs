//! The folders of the mods folder: each is one mod, read the way `listMods` of `src/mods.ts` read it.

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::Value;

/// The manifest every mod carries.
const MANIFEST: &str = ".claude-plugin/plugin.json";

/// How a mod got into the mods folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Source {
    Git,
    Link,
    Folder,
}

/// One subfolder of the mods folder. `plugin` is the name in its plugin.json, none when that is unreadable.
#[derive(Debug, Clone)]
pub(crate) struct Mod {
    pub(crate) dir: PathBuf,
    pub(crate) folder: String,
    pub(crate) plugin: Option<String>,
    pub(crate) version: Option<String>,
    pub(crate) source: Source,
}

/// The `name` and `version` of the plugin.json in `dir`; each is none unless it is a string.
pub(crate) fn read_manifest(dir: &Path) -> (Option<String>, Option<String>) {
    let parsed = fs::read_to_string(dir.join(MANIFEST))
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok());
    let text_of = |key: &str| {
        parsed
            .as_ref()
            .and_then(|json| json.get(key))
            .and_then(Value::as_str)
            .map(str::to_owned)
    };

    (text_of("name"), text_of("version"))
}

/// Whether `path` is a symbolic link, even a dangling one.
pub(crate) fn is_link(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_symlink())
}

/// True for a dangling symlink too, which `Path::exists` reports as missing.
pub(crate) fn exists_or_is_link(path: &Path) -> bool {
    is_link(path) || path.exists()
}

/// Whether `name` may name a mod: letters, digits, `.`, `_` and `-`, starting with a letter or digit.
pub(crate) fn valid_name(name: &str) -> bool {
    let mut chars = name.chars();

    chars
        .next()
        .is_some_and(|first| first.is_ascii_alphanumeric())
        && chars.all(|next| next.is_ascii_alphanumeric() || matches!(next, '.' | '_' | '-'))
}

/// Every mod in `dir`, by folder name as JavaScript sorts it. A missing folder holds none; dot folders are not mods.
pub(crate) fn list_mods(dir: &Path) -> Vec<Mod> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut folders: Vec<String> = entries
        .filter_map(Result::ok)
        .filter(|entry| {
            entry
                .file_type()
                .is_ok_and(|kind| kind.is_dir() || kind.is_symlink())
        })
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| !name.starts_with('.'))
        .collect();

    folders.sort_by(|left, right| left.encode_utf16().cmp(right.encode_utf16()));

    folders
        .into_iter()
        .map(|folder| {
            let path = dir.join(&folder);
            let (plugin, version) = read_manifest(&path);
            let source = if is_link(&path) {
                Source::Link
            } else if path.join(".git").exists() {
                Source::Git
            } else {
                Source::Folder
            };

            Mod {
                dir: path,
                folder,
                plugin,
                version,
                source,
            }
        })
        .collect()
}
