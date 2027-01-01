//! What the providers of this workspace's checkouts leave out of a listing. A checkout that cannot be read leaves
//! nothing out.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use ob::providers::PROVIDERS;
use ob_cli::{Env, GitCli};
use ob_detect::{gather, report};
use ob_provider::{Activation, withheld_tools};

fn activations(env: &Env, dir: &Path) -> Option<Vec<Activation>> {
    let read = ob_config_run::provider_config(env, &GitCli, Some(dir.to_str()?)).ok()?;
    let listing = report(
        PROVIDERS,
        &gather(PROVIDERS, &read.dir),
        &read.config,
        &read.overrides,
    );

    Some(listing.providers)
}

/// The worktrees directly under the workspace folder.
fn checkouts(folder: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.join(".git").exists())
        .collect()
}

/// The MCP tools no checkout of the bound workspace has a provider for.
pub(crate) fn tools() -> BTreeSet<&'static str> {
    Env::from_process(PROVIDERS.vocabulary())
        .and_then(|env| {
            let folder = env.root.join(env.name.as_deref()?);

            checkouts(&folder)
                .iter()
                .map(|dir| activations(&env, dir))
                .collect::<Option<Vec<_>>>()
        })
        .map_or_default(|found| withheld_tools(PROVIDERS, &found))
}

/// The plugin skills the config of the checkout at `dir` turns off.
pub(crate) fn disabled_skills(dir: &Path) -> Vec<(&'static str, &'static str)> {
    Env::from_process(PROVIDERS.vocabulary())
        .and_then(|env| activations(&env, dir))
        .map_or_default(|found| ob_provider::disabled_skills(PROVIDERS, &found))
}
