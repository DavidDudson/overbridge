//! `overbridge mods ls`: one tab-separated line per mod (folder, version, source, state), the user's mods first, then the bundled ones.

use std::collections::HashSet;
use std::fs;
use std::path::Path;

use crate::failure::Failure;
use crate::folder::{Mod, Source, list_mods};
use crate::{Env, Run};

/// Where the bundled mods come from.
#[derive(Clone, Copy)]
pub(crate) struct Bundled<'dir> {
    pub(crate) dir: &'dir Path,
    pub(crate) enabled: bool,
}

/// How one row reads a mod: its source label, the marketplace sources that load, and what to say when it is not among them.
struct Look<'text> {
    source: String,
    loaded: &'text HashSet<String>,
    not_loaded: &'text str,
}

/// A command's stdout and stderr, trimmed and joined, for an error message.
fn combined(run: &Run) -> String {
    [run.stdout.trim(), run.stderr.trim()]
        .iter()
        .filter(|text| !text.is_empty())
        .copied()
        .collect::<Vec<_>>()
        .join("\n")
}

fn source_of(env: &Env<'_>, found: &Mod) -> String {
    match found.source {
        Source::Link => format!(
            "link {}",
            fs::read_link(&found.dir).map_or_default(|target| target.display().to_string())
        ),
        Source::Git => {
            let remote = env
                .runner
                .run(&["git", "remote", "get-url", "origin"], Some(&found.dir));

            if remote.ok {
                format!("git {}", remote.stdout.trim())
            } else {
                "git (no origin)".to_owned()
            }
        }
        Source::Folder => "folder".to_owned(),
    }
}

/// One row; validates the mod, since a mod that fails `claude plugin validate` does not load.
fn row(env: &Env<'_>, found: &Mod, look: &Look<'_>) -> String {
    let validation = env.runner.run(
        &["claude", "plugin", "validate", &found.dir.to_string_lossy()],
        None,
    );
    let state = if validation.ok {
        if look.loaded.contains(&format!("./{}", found.folder)) {
            "valid".to_owned()
        } else {
            format!("valid, not loaded: {}", look.not_loaded)
        }
    } else {
        format!(
            "invalid: {}",
            combined(&validation).split('\n').next().unwrap_or_default()
        )
    };

    [
        found.folder.as_str(),
        found.version.as_deref().unwrap_or("-"),
        look.source.as_str(),
        state.as_str(),
    ]
    .join("\t")
}

fn sources_of(entries: &[(String, String)]) -> HashSet<String> {
    entries.iter().map(|(_, source)| source.clone()).collect()
}

/// One line per bundled mod. A user mod with the same marketplace name overrides it, and a bad bundled marketplace is one line.
fn bundled_lines(
    env: &Env<'_>,
    bundled: Bundled<'_>,
    user_entries: &[(String, String)],
) -> Vec<String> {
    let shipped = match ob_ws::bundled_entries(bundled.dir) {
        Ok(shipped) => shipped,
        Err(fault) => {
            return vec![format!(
                "(bundled)\t-\tbundled {}\tnot loaded: {fault}",
                bundled.dir.display()
            )];
        }
    };
    let loaded = if bundled.enabled {
        sources_of(&shipped)
    } else {
        HashSet::new()
    };
    let not_loaded = if bundled.enabled {
        "this overbridge build's mods/.claude-plugin/marketplace.json does not list it"
    } else {
        "bundled-mods is false in the root config.yml"
    };

    list_mods(bundled.dir)
        .iter()
        .map(|found| {
            let listed = shipped
                .iter()
                .find(|(_, source)| *source == format!("./{}", found.folder))
                .map(|(name, _)| name.as_str());
            let name = listed.or(found.plugin.as_deref());
            let source = format!("bundled {}", found.dir.display());
            let overridden = name.and_then(|plugin| {
                user_entries
                    .iter()
                    .find(|(user_name, _)| user_name == plugin)
            });

            overridden.map_or_else(
                || {
                    row(
                        env,
                        found,
                        &Look {
                            source: source.clone(),
                            loaded: &loaded,
                            not_loaded,
                        },
                    )
                },
                |(_, user_source)| {
                    [
                        found.folder.as_str(),
                        found.version.as_deref().unwrap_or("-"),
                        source.as_str(),
                        &format!(
                            "overridden by your mod {}",
                            user_source.strip_prefix("./").unwrap_or(user_source)
                        ),
                    ]
                    .join("\t")
                },
            )
        })
        .collect()
}

/// The `ls` lines of the mods folder `dir`, then the bundled ones.
pub(crate) fn lines(
    env: &Env<'_>,
    dir: &Path,
    bundled: Option<Bundled<'_>>,
) -> Result<Vec<String>, Failure> {
    let entries = ob_ws::mods_entries(dir).map_err(|fault| Failure::new(fault.to_string()))?;
    let loaded = sources_of(&entries);
    let not_loaded = "'overbridge mods update' adds it unless another mod has its plugin name";
    let mut out: Vec<String> = list_mods(dir)
        .iter()
        .map(|found| {
            row(
                env,
                found,
                &Look {
                    source: source_of(env, found),
                    loaded: &loaded,
                    not_loaded,
                },
            )
        })
        .collect();

    if let Some(shipped) = bundled {
        out.extend(bundled_lines(env, shipped, &entries));
    }

    Ok(out)
}
