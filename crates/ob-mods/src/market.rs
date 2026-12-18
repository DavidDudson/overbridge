//! The mods folder's marketplace.json, rewritten the way `writeModsMarketplace` of `src/mods.ts` wrote it.

use std::fs;
use std::path::Path;

use serde::Serialize;

use crate::failure::Failure;
use crate::folder::{Mod, list_mods};

const MARKETPLACE_FILE: &str = ".claude-plugin/marketplace.json";

#[derive(Serialize)]
struct Owner {
    name: &'static str,
}

#[derive(Serialize)]
struct Plugin<'mods> {
    name: &'mods str,
    source: String,
}

#[derive(Serialize)]
struct Marketplace<'mods> {
    name: &'static str,
    owner: Owner,
    description: &'static str,
    plugins: Vec<Plugin<'mods>>,
}

/// The marketplace for `mods`: one plugin per mod with a named plugin.json, the first folder winning a name clash.
fn marketplace(mods: &[Mod]) -> Marketplace<'_> {
    let mut plugins: Vec<Plugin<'_>> = Vec::new();

    for found in mods {
        let Some(name) = found.plugin.as_deref() else {
            continue;
        };

        if plugins.iter().all(|plugin| plugin.name != name) {
            plugins.push(Plugin {
                name,
                source: format!("./{}", found.folder),
            });
        }
    }

    Marketplace {
        name: ob_ws::MODS_MARKETPLACE,
        owner: Owner { name: "overbridge" },
        description: "Claude Code mods installed with overbridge mods",
        plugins,
    }
}

/// Rewrite marketplace.json to the folders it lists now, minus `drop`, so it only ever holds mods that passed their checks.
/// A rename keeps tabs launching at once from reading a half-written file.
pub(crate) fn drop_from(dir: &Path, drop: &str) -> Result<(), Failure> {
    let listed = ob_ws::mods_entries(dir).map_err(|fault| Failure::new(fault.to_string()))?;
    let keep: Vec<&str> = listed
        .iter()
        .map(|(_, source)| source.strip_prefix("./").unwrap_or(source))
        .filter(|folder| *folder != drop)
        .collect();
    let kept: Vec<Mod> = list_mods(dir)
        .into_iter()
        .filter(|found| keep.contains(&found.folder.as_str()))
        .collect();
    let file = dir.join(MARKETPLACE_FILE);
    let failed = |err: std::io::Error| Failure::new(err.to_string());
    let mut text = serde_json::to_string_pretty(&marketplace(&kept))
        .map_err(|err| Failure::new(err.to_string()))?;
    let temporary = dir.join(format!("{MARKETPLACE_FILE}.{}.tmp", std::process::id()));

    text.push('\n');
    fs::create_dir_all(dir.join(".claude-plugin")).map_err(failed)?;
    fs::write(&temporary, text).map_err(failed)?;

    fs::rename(&temporary, &file).map_err(failed)
}
