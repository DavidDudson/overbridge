//! User mods that share a plugin name with a bundled mod, so the bundled one never loads.

use std::fs;
use std::path::Path;

use crate::deps::Deps;
use crate::fail::{Fail, Res};
use crate::list::bundled_entries;
use crate::model::{
    Entry, REBUILD_HINT, exists_or_link, is_link, marketplace_entries, read_manifest, valid_name,
    write_marketplace,
};

/// Where a shadowing mod folder moves to; a dot folder, so it is never read as a mod.
const SHADOWED_DIR: &str = ".shadowed";

/// How a user mod that overrides a bundled one compares with it. `Dead` and `Stale` are moved aside; `Newer` stays.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum State {
    Dead,
    Stale,
    Newer,
}

impl State {
    const fn word(self) -> &'static str {
        match self {
            Self::Dead => "dead",
            Self::Stale => "stale",
            Self::Newer => "newer",
        }
    }
}

/// A user mod whose plugin name a bundled mod also has.
#[derive(Debug, Clone)]
pub(crate) struct Shadow {
    pub(crate) folder: String,
    pub(crate) plugin: String,
    pub(crate) state: State,
    pub(crate) detail: String,
}

fn release_of(text: &str) -> String {
    format!("v{}", text.strip_prefix('v').unwrap_or(text))
}

fn release_parts(release: &str) -> Option<[u64; 3]> {
    let mut parts = release.strip_prefix('v')?.split('.');
    let mut next = || parts.next()?.parse::<u64>().ok();
    let found = [next()?, next()?, next()?];

    parts.next().is_none().then_some(found)
}

/// Whether `candidate` is a later release than `current`; a rev or `dev` on either side cannot be ordered, so is never newer.
pub(crate) fn is_newer_release(candidate: &str, current: &str) -> bool {
    match (release_parts(candidate), release_parts(current)) {
        (Some(left), Some(right)) => left > right,
        _ => false,
    }
}

fn judge(dir: &Path, entry: &Entry, bundled_version: Option<&str>) -> Shadow {
    let folder = entry.source.trim_start_matches("./").to_owned();
    let (name, version) = read_manifest(&dir.join(&folder));
    let make = |state, detail: String| Shadow {
        folder: folder.clone(),
        plugin: entry.name.clone(),
        state,
        detail,
    };

    if name.is_none() {
        return make(
            State::Dead,
            "its folder is gone or has no plugin.json".to_owned(),
        );
    }
    let newer = match (version.as_deref(), bundled_version) {
        (Some(user), Some(bundled)) => is_newer_release(&release_of(user), &release_of(bundled)),
        _ => false,
    };
    let own = version.as_deref().unwrap_or("unknown");
    let shipped = bundled_version.unwrap_or("unknown");

    if newer {
        make(
            State::Newer,
            format!("version {own} is newer than the bundled {shipped}"),
        )
    } else {
        make(
            State::Stale,
            format!("version {own} is not newer than the bundled {shipped}"),
        )
    }
}

/// The user's mods in `dir` that override a mod bundled in `bundled`, each judged.
fn shadowing(dir: &Path, bundled: &Path) -> Res<Vec<Shadow>> {
    let Ok(shipped) = bundled_entries(bundled) else {
        return Ok(Vec::new());
    };

    Ok(marketplace_entries(dir, REBUILD_HINT)?
        .iter()
        .filter_map(|entry| {
            let over = shipped.iter().find(|ship| ship.name == entry.name)?;
            let version = read_manifest(&bundled.join(&over.source)).1;

            Some(judge(dir, entry, version.as_deref()))
        })
        .collect())
}

/// Take one shadowing mod out of `dir`: unlink a link, move a folder aside, drop the entry either way.
fn set_aside(dir: &Path, folder: &str, stamp: &str) -> Res<String> {
    let path = dir.join(folder);
    let inside = valid_name(folder) && exists_or_link(&path);

    write_marketplace(dir, &[], &[folder.to_owned()])?;
    if !inside {
        return Ok(format!(
            "dropped {folder} from {}",
            dir.join(".claude-plugin/marketplace.json").display()
        ));
    }
    if is_link(&path) {
        fs::remove_file(&path).map_err(|err| Fail::io(&err))?;

        return Ok(format!(
            "removed the link {} (its target is untouched)",
            path.display()
        ));
    }
    let aside = dir.join(SHADOWED_DIR).join(format!("{folder}-{stamp}"));

    fs::create_dir_all(dir.join(SHADOWED_DIR)).map_err(|err| Fail::io(&err))?;
    fs::rename(&path, &aside).map_err(|err| Fail::io(&err))?;

    Ok(format!("moved {} to {}", path.display(), aside.display()))
}

/// Take each user mod that shadows a bundled one and is dead or not newer out of the mods marketplace, so the bundled one
/// loads. Nothing is deleted. Returns the newer ones, which stay.
pub(crate) fn remove_shadowing(deps: &Deps<'_>, bundled: &Path, stamp: &str) -> Res<Vec<Shadow>> {
    let shadows = shadowing(deps.dir, bundled)?;

    for shadow in shadows.iter().filter(|found| found.state != State::Newer) {
        let done = set_aside(deps.dir, &shadow.folder, stamp)?;

        deps.say(&format!(
            "mod {} overrides the bundled {} and is {} ({}): {done}, so the bundled one loads",
            shadow.folder,
            shadow.plugin,
            shadow.state.word(),
            shadow.detail
        ));
    }

    Ok(shadows
        .into_iter()
        .filter(|found| found.state == State::Newer)
        .collect())
}
