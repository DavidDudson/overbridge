//! `overbridge mods install <git-url|path> [--name x]`: clone or link a mod, check it, and add it to the marketplace.

use std::fs;
use std::path::Path;

use crate::Env;
use crate::check::{MANIFEST, check_mod, default_name, fetch_mod, is_git_url, resolve};
use crate::failure::Failure;
use crate::folder::{exists_or_is_link, is_link, list_mods, valid_name};
use crate::market::{Change, rewrite};

/// Remove a mod's folder, or only the link to a linked one.
pub(crate) fn remove_folder(path: &Path) -> std::io::Result<()> {
    if is_link(path) || !path.is_dir() {
        fs::remove_file(path)
    } else {
        fs::remove_dir_all(path)
    }
}

/// Install `source` into the mods folder `dir`: the line to print, and the warnings printed before it.
pub(crate) fn install(
    env: &Env<'_>,
    dir: &Path,
    source: &str,
    name: Option<&str>,
    out: &mut Vec<String>,
) -> Result<(), Failure> {
    let folder = name.map_or_else(|| default_name(source), str::to_owned);

    if !valid_name(&folder) {
        return Err(Failure::new(format!(
            "'{folder}' is not a valid mod name: use letters, digits, '.', '_' and '-', starting with a letter or digit. Pass one with --name."
        )));
    }
    let dest = dir.join(&folder);

    if exists_or_is_link(&dest) {
        return Err(Failure::new(format!(
            "a mod named '{folder}' is already installed at {}. Remove it with 'overbridge mods rm {folder}' or pick another --name.",
            dest.display()
        )));
    }
    if !is_git_url(source) && !resolve(env.cwd, source).exists() {
        return Err(Failure::new(format!(
            "{} does not exist: pass a git URL or a folder holding {MANIFEST}",
            resolve(env.cwd, source).display()
        )));
    }
    fs::create_dir_all(dir).map_err(|err| Failure::new(err.to_string()))?;

    let problem = fetch_mod(env, source, &dest).or_else(|| check_mod(env, dir, &dest, &folder));

    if let Some(reason) = problem {
        // the folder may not exist yet when the fetch failed
        remove_folder(&dest).unwrap_or_default();

        if let Err(cleanup) = rewrite(
            dir,
            &Change {
                add: &[],
                drop: &[folder],
            },
        ) {
            out.push(format!(
                "warning: could not update the marketplace after removing {}: {cleanup}",
                dest.display()
            ));
        }

        return Err(Failure::new(format!(
            "{source} was not installed: {reason}"
        )));
    }
    rewrite(
        dir,
        &Change {
            add: std::slice::from_ref(&folder),
            drop: &[],
        },
    )?;
    let plugin = list_mods(dir)
        .into_iter()
        .find(|found| found.folder == folder)
        .ok_or_else(|| {
            Failure::new(format!(
                "{} vanished while it was being installed",
                dest.display()
            ))
        })?
        .plugin
        .unwrap_or_default();

    out.push(format!(
        "installed {folder} ({plugin}@{}) from {source}; each workspace Claude started from now on loads it",
        ob_ws::MODS_MARKETPLACE
    ));

    Ok(())
}
