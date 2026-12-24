//! The mods folder: its mods, and the marketplace.json only the mods commands write.

use std::fs;
use std::path::{Component, Path, PathBuf};

use serde::Serialize;
use serde_json::Value;

use crate::fail::{Fail, Res};

/// A mod's plugin manifest, from the mod's folder.
pub(crate) const MANIFEST: &str = ".claude-plugin/plugin.json";

const MARKETPLACE_FILE: &str = ".claude-plugin/marketplace.json";

/// The marketplace the mods folder declares.
pub(crate) const MODS_MARKETPLACE: &str = ob_ws::MODS_MARKETPLACE;

/// How to repair a mods folder's marketplace.json.
pub(crate) const REBUILD_HINT: &str = "delete it and run 'overbridge mods update' to rebuild it";

/// How a mod got into the mods folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Source {
    Git,
    Link,
    Folder,
}

/// One subfolder of the mods folder; `plugin` is the name in its plugin.json, none when that is unreadable.
#[derive(Debug, Clone)]
pub(crate) struct Mod {
    pub(crate) dir: PathBuf,
    pub(crate) folder: String,
    pub(crate) plugin: Option<String>,
    pub(crate) version: Option<String>,
    pub(crate) source: Source,
}

/// A plugin a marketplace.json lists.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Entry {
    pub(crate) name: String,
    pub(crate) source: String,
}

/// The name and version in the plugin.json of the mod at `dir`; each is none when it is missing or not text.
pub(crate) fn read_manifest(dir: &Path) -> (Option<String>, Option<String>) {
    let parsed = fs::read_to_string(dir.join(MANIFEST))
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok());
    let field = |key: &str| {
        parsed
            .as_ref()
            .and_then(|object| object.get(key))
            .and_then(Value::as_str)
            .map(str::to_owned)
    };

    (field("name"), field("version"))
}

pub(crate) fn is_link(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_symlink())
}

/// True for a dangling symlink too, which `exists` reports as missing.
pub(crate) fn exists_or_link(path: &Path) -> bool {
    is_link(path) || path.exists()
}

/// Every mod in `dir`, by folder name. A missing folder holds none; dot folders are not mods.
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

    folders.sort();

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

/// The plugins marketplace.json in `dir` lists; `fix` says how to repair a bad file.
pub(crate) fn marketplace_entries(dir: &Path, fix: &str) -> Res<Vec<Entry>> {
    let file = dir.join(MARKETPLACE_FILE);
    let Ok(text) = fs::read_to_string(&file) else {
        return Ok(Vec::new());
    };
    let parsed: Value = serde_json::from_str(&text).map_err(|err| {
        Fail::new(format!(
            "{} is not valid JSON ({err}). {fix}",
            file.display()
        ))
    })?;
    let plugins = parsed
        .get("plugins")
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice);

    Ok(plugins
        .iter()
        .filter_map(|plugin| {
            Some(Entry {
                name: plugin.get("name")?.as_str()?.to_owned(),
                source: plugin.get("source")?.as_str()?.to_owned(),
            })
        })
        .collect())
}

#[derive(Serialize)]
struct Owner {
    name: &'static str,
}

#[derive(Serialize)]
struct Row<'mods> {
    name: &'mods str,
    source: String,
}

#[derive(Serialize)]
struct Marketplace<'mods> {
    name: &'static str,
    owner: Owner,
    description: &'static str,
    plugins: Vec<Row<'mods>>,
}

/// The marketplace file's text for `mods`: one plugin per mod with a named plugin.json, the first folder winning a name clash.
fn marketplace_text(mods: &[Mod]) -> Res<String> {
    let mut seen: Vec<&str> = Vec::new();
    let mut plugins = Vec::new();

    for found in mods {
        let Some(name) = found.plugin.as_deref() else {
            continue;
        };

        if !seen.contains(&name) {
            seen.push(name);
            plugins.push(Row {
                name,
                source: format!("./{}", found.folder),
            });
        }
    }
    let market = Marketplace {
        name: MODS_MARKETPLACE,
        owner: Owner { name: "overbridge" },
        description: "Claude Code mods installed with overbridge mods",
        plugins,
    };

    serde_json::to_string_pretty(&market)
        .map(|text| format!("{text}\n"))
        .map_err(|err| Fail::new(err.to_string()))
}

/// Rewrite marketplace.json to the folders it lists, plus `add` and minus `drop`, so it only holds mods that passed the checks.
/// A rename keeps tabs that launch at once from reading a half-written file.
pub(crate) fn write_marketplace(dir: &Path, add: &[String], drop: &[String]) -> Res<()> {
    let mut keep: Vec<String> = marketplace_entries(dir, REBUILD_HINT)?
        .into_iter()
        .map(|entry| entry.source.trim_start_matches("./").to_owned())
        .collect();

    keep.extend(add.iter().cloned());
    keep.retain(|folder| !drop.contains(folder));
    let chosen: Vec<Mod> = list_mods(dir)
        .into_iter()
        .filter(|found| keep.contains(&found.folder))
        .collect();
    let file = dir.join(MARKETPLACE_FILE);
    let scratch = file.with_extension(format!("json.{}.tmp", std::process::id()));

    fs::create_dir_all(dir.join(".claude-plugin")).map_err(|err| Fail::io(&err))?;
    fs::write(&scratch, marketplace_text(&chosen)?).map_err(|err| Fail::io(&err))?;

    fs::rename(&scratch, &file).map_err(|err| Fail::io(&err))
}

/// Whether `name` is a valid mod folder name: letters, digits, `.`, `_` and `-`, starting with a letter or digit.
pub(crate) fn valid_name(name: &str) -> bool {
    let mut chars = name.chars();

    chars
        .next()
        .is_some_and(|first| first.is_ascii_alphanumeric())
        && chars.all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-'))
}

/// `path` made absolute against the working folder, with `.` and `..` folded away, as `path.resolve` does.
pub(crate) fn resolve(path: &str) -> PathBuf {
    let start = if Path::new(path).is_absolute() {
        PathBuf::new()
    } else {
        std::env::current_dir().unwrap_or_default()
    };
    let mut out = start;

    for part in Path::new(path).components() {
        match part {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            Component::Normal(name) => out.push(name),
            Component::RootDir | Component::Prefix(_) => out.push(part.as_os_str()),
        }
    }

    out
}
