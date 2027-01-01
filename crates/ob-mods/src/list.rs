use crate::deps::Deps;
use crate::fail::{Fail, Res};
use crate::install::remove_folder;
use crate::model::{
    Entry, Mod, REBUILD_HINT, Source, exists_or_link, is_link, list_mods, marketplace_entries,
    valid_name, write_marketplace,
};
use crate::runner::Run;

pub(crate) const REINSTALL_HINT: &str = "Reinstall overbridge";

fn first_line(run: &Run) -> String {
    run.combined().lines().next().unwrap_or_default().to_owned()
}

struct Look<'look> {
    source: String,
    loaded: &'look [String],
    not_loaded: &'look str,
    /// The sources `mods-off` switches off.
    off: &'look [String],
}

/// Validates the mod: one that fails `claude plugin validate` does not load.
fn row(deps: &Deps<'_>, found: &Mod, look: &Look<'_>) -> String {
    let validation = deps.run(
        &["claude", "plugin", "validate", &found.dir.to_string_lossy()],
        None,
    );
    let source = format!("./{}", found.folder);
    let state = if !validation.ok {
        format!("invalid: {}", first_line(&validation))
    } else if look.off.contains(&source) {
        "valid, off: listed in mods-off".to_owned()
    } else if look.loaded.contains(&source) {
        "valid".to_owned()
    } else {
        format!("valid, not loaded: {}", look.not_loaded)
    };

    [
        found.folder.as_str(),
        found.version.as_deref().unwrap_or("-"),
        look.source.as_str(),
        state.as_str(),
    ]
    .join("\t")
}

fn source_of(deps: &Deps<'_>, found: &Mod) -> String {
    match found.source {
        Source::Link => format!(
            "link {}",
            std::fs::read_link(&found.dir).unwrap_or_default().display()
        ),
        Source::Git => {
            let remote = deps.run(&["git", "remote", "get-url", "origin"], Some(&found.dir));

            if remote.ok {
                format!("git {}", remote.stdout.trim())
            } else {
                "git (no origin)".to_owned()
            }
        }
        Source::Folder => "folder".to_owned(),
    }
}

fn sources(entries: &[Entry]) -> Vec<String> {
    entries.iter().map(|entry| entry.source.clone()).collect()
}

/// The sources of the entries `mods-off` names.
fn switched_off(entries: &[Entry], off: &[String]) -> Vec<String> {
    entries
        .iter()
        .filter(|entry| off.contains(&entry.name))
        .map(|entry| entry.source.clone())
        .collect()
}

pub(crate) fn bundled_entries(dir: &std::path::Path) -> Res<Vec<Entry>> {
    marketplace_entries(dir, REINSTALL_HINT)
}

/// A user mod with the same plugin name overrides a bundled one; a bad bundled marketplace is one line.
fn bundled_lines(deps: &Deps<'_>, user: &[Entry]) -> Vec<String> {
    let Some(dir) = deps.bundled else {
        return Vec::new();
    };
    let shipped = match bundled_entries(dir) {
        Ok(shipped) => shipped,
        Err(Fail(why)) => {
            return vec![
                [
                    "(bundled)",
                    "-",
                    &format!("bundled {}", dir.display()),
                    &format!("not loaded: {why}"),
                ]
                .join("\t"),
            ];
        }
    };
    let disabled = !deps.bundled_enabled;
    let loaded = if disabled {
        Vec::new()
    } else {
        sources(&shipped)
    };
    let off = switched_off(&shipped, deps.off);
    let not_loaded = if disabled {
        "bundled-mods is false in the root config.yml"
    } else {
        "this overbridge build's mods/.claude-plugin/marketplace.json does not list it"
    };

    list_mods(dir)
        .iter()
        .map(|found| {
            let name = shipped
                .iter()
                .find(|entry| entry.source == format!("./{}", found.folder))
                .map(|entry| entry.name.as_str())
                .or(found.plugin.as_deref());
            let source = format!("bundled {}", found.dir.display());

            match user.iter().find(|entry| Some(entry.name.as_str()) == name) {
                Some(over) => [
                    found.folder.as_str(),
                    found.version.as_deref().unwrap_or("-"),
                    source.as_str(),
                    &format!(
                        "overridden by your mod {}",
                        over.source.trim_start_matches("./")
                    ),
                ]
                .join("\t"),
                None => row(
                    deps,
                    found,
                    &Look {
                        source,
                        loaded: &loaded,
                        not_loaded,
                        off: &off,
                    },
                ),
            }
        })
        .collect()
}

/// One tab-separated line per mod: folder, version, source, state; user mods first, then bundled.
pub(crate) fn lines(deps: &Deps<'_>) -> Res<Vec<String>> {
    let entries = marketplace_entries(deps.dir, REBUILD_HINT)?;
    let loaded = sources(&entries);
    let off = switched_off(&entries, deps.off);
    let not_loaded = "'overbridge mods update' adds it unless another mod has its plugin name";
    let mut own: Vec<String> = list_mods(deps.dir)
        .iter()
        .map(|found| {
            let look = Look {
                source: source_of(deps, found),
                loaded: &loaded,
                not_loaded,
                off: &off,
            };

            row(deps, found, &look)
        })
        .collect();

    own.extend(bundled_lines(deps, &entries));

    Ok(own)
}

/// A linked mod loses only the link; also drops the marketplace entry.
pub(crate) fn remove(deps: &Deps<'_>, name: &str) -> Res<()> {
    let path = deps.dir.join(name);

    if !valid_name(name) || !exists_or_link(&path) {
        return Err(Fail::new(format!(
            "no mod named '{name}' in {}; 'overbridge mods ls' lists them",
            deps.dir.display()
        )));
    }
    let linked = is_link(&path);

    remove_folder(&path)?;
    write_marketplace(deps.dir, &[], &[name.to_owned()])?;
    deps.say(&if linked {
        format!(
            "removed the link {} (its target is untouched)",
            path.display()
        )
    } else {
        format!("removed {}", path.display())
    });

    Ok(())
}
