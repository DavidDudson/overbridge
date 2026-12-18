//! The Claude plugin settings a workspace loads with `--settings`: the overbridge plugins, the user's mods and the mods bundled with
//! overbridge (`src/plugins.ts` and the settings half of `src/mods.ts`).

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value as Json, json};

const MARKETPLACE_FILE: &str = ".claude-plugin/marketplace.json";

/// The marketplace the user's mods folder declares; each mod is enabled as `<name>@overbridge-mods`.
pub const MODS_MARKETPLACE: &str = "overbridge-mods";

/// The marketplace the package's own `mods/` folder declares.
pub const BUNDLED_MODS_MARKETPLACE: &str = "overbridge-bundled-mods";

/// Marketplace and enable settings, as Claude reads them from settings.json or `--settings`. Empty when no marketplace is named.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PluginSettings {
    marketplaces: Map<String, Json>,
    enabled: Map<String, Json>,
}

impl PluginSettings {
    /// Settings that register `dir` as the directory marketplace `marketplace` and enable `plugins` from it.
    fn directory<'name>(
        marketplace: &str,
        dir: &Path,
        plugins: impl IntoIterator<Item = &'name str>,
    ) -> Self {
        let mut out = Self::default();
        out.marketplaces.insert(
            marketplace.to_owned(),
            json!({ "source": { "source": "directory", "path": dir.display().to_string() } }),
        );

        for plugin in plugins {
            out.enabled
                .insert(format!("{plugin}@{marketplace}"), Json::Bool(true));
        }

        out
    }

    /// `self` with `add` laid over it: nothing changes when `add` names no marketplace.
    #[must_use]
    pub fn merged(mut self, add: &Self) -> Self {
        if add.marketplaces.is_empty() {
            return self;
        }
        self.marketplaces.extend(add.marketplaces.clone());
        self.enabled.extend(add.enabled.clone());

        self
    }

    /// The keys a settings file holds, in the order Claude's settings are written: none when empty.
    pub fn extend_into(&self, settings: &mut Map<String, Json>) {
        if self.marketplaces.is_empty() {
            return;
        }
        settings.insert(
            "extraKnownMarketplaces".to_owned(),
            Json::Object(self.marketplaces.clone()),
        );
        settings.insert(
            "enabledPlugins".to_owned(),
            Json::Object(self.enabled.clone()),
        );
    }

    /// The settings as a JSON object.
    #[must_use]
    pub fn to_json(&self) -> Json {
        let mut out = Map::new();
        self.extend_into(&mut out);

        Json::Object(out)
    }

    /// The plugin names this enables from the user's mods marketplace.
    #[must_use]
    pub fn user_mod_names(&self) -> Vec<&str> {
        let suffix = format!("@{MODS_MARKETPLACE}");

        self.enabled
            .keys()
            .filter_map(|key| key.strip_suffix(suffix.as_str()))
            .collect()
    }
}

/// A marketplace.json that cannot be read as one.
#[derive(Debug, thiserror::Error)]
#[error("{file} is not valid JSON ({reason}); {fix}")]
pub struct MarketplaceFault {
    file: String,
    reason: String,
    fix: &'static str,
}

/// How to repair a mods folder's marketplace.json.
const REBUILD_HINT: &str = "delete it and run 'overbridge mods update' to rebuild it";

/// How to repair the bundled mods' marketplace.json.
const REINSTALL_HINT: &str = "reinstall overbridge";

/// The `(name, source)` of each plugin `dir`'s marketplace.json lists; none when it has no such file.
fn marketplace_entries(
    dir: &Path,
    fix: &'static str,
) -> Result<Vec<(String, String)>, MarketplaceFault> {
    let file = dir.join(MARKETPLACE_FILE);

    let Ok(text) = fs::read_to_string(&file) else {
        return Ok(Vec::new());
    };
    let parsed: Json = serde_json::from_str(&text).map_err(|fault| MarketplaceFault {
        file: file.display().to_string(),
        reason: fault.to_string(),
        fix,
    })?;

    Ok(parsed
        .get("plugins")
        .and_then(Json::as_array)
        .into_iter()
        .flatten()
        .filter_map(|plugin| {
            Some((
                plugin.get("name")?.as_str()?.to_owned(),
                plugin.get("source")?.as_str()?.to_owned(),
            ))
        })
        .collect())
}

/// The `(name, source)` of each plugin the user's mods folder `dir` lists.
///
/// # Errors
/// The marketplace.json is not JSON.
pub fn mods_entries(dir: &Path) -> Result<Vec<(String, String)>, MarketplaceFault> {
    marketplace_entries(dir, REBUILD_HINT)
}

/// The `(name, source)` of each plugin the bundled mods folder `dir` lists.
///
/// # Errors
/// The marketplace.json is not JSON.
pub fn bundled_entries(dir: &Path) -> Result<Vec<(String, String)>, MarketplaceFault> {
    marketplace_entries(dir, REINSTALL_HINT)
}

/// The overbridge plugins the package at `package` ships: its marketplace registered as a directory, every plugin enabled. Empty when
/// the package ships no readable marketplace.
#[must_use]
pub fn plugin_settings(package: &Path) -> PluginSettings {
    let Ok(text) = fs::read_to_string(package.join(MARKETPLACE_FILE)) else {
        return PluginSettings::default();
    };
    let Ok(parsed) = serde_json::from_str::<Json>(&text) else {
        return PluginSettings::default();
    };
    let (Some(name), Some(plugins)) = (
        parsed.get("name").and_then(Json::as_str),
        parsed.get("plugins").and_then(Json::as_array),
    ) else {
        return PluginSettings::default();
    };
    let names = plugins.iter().filter_map(|plugin| {
        plugin.get("source")?.as_str()?;
        plugin.get("name")?.as_str()
    });

    PluginSettings::directory(name, package, names)
}

/// The mods folder: the root config's `mods-dir` (absolute, `~/` or root-relative), else `mods` in Claude's config folder.
#[must_use]
pub fn mods_dir(
    configured: Option<&str>,
    home: &Path,
    claude_config: Option<&str>,
    root: &Path,
) -> PathBuf {
    let Some(configured) = configured else {
        return claude_config
            .filter(|dir| !dir.is_empty())
            .map_or_else(|| home.join(".claude"), PathBuf::from)
            .join("mods");
    };

    if configured == "~" {
        return home.to_path_buf();
    }

    if let Some(rest) = configured.strip_prefix("~/") {
        return home.join(rest);
    }

    root.join(configured)
}

/// The user's mods folder as a directory marketplace with each mod enabled. A failure is reported to `warn` and loads none.
#[must_use]
pub fn mods_settings(dir: &Path, warn: &dyn Fn(&str)) -> PluginSettings {
    match marketplace_entries(dir, REBUILD_HINT) {
        Ok(entries) if entries.is_empty() => PluginSettings::default(),
        Ok(entries) => PluginSettings::directory(
            MODS_MARKETPLACE,
            dir,
            entries.iter().map(|(name, _)| name.as_str()),
        ),
        Err(fault) => {
            warn(&format!(
                "warning: could not load the Claude Code mods: {fault}"
            ));

            PluginSettings::default()
        }
    }
}

/// The mods that ship with overbridge, loaded in place from `dir`, leaving out each plugin the user installed under the same name.
#[must_use]
pub fn bundled_mods_settings(
    dir: &Path,
    overridden: &[&str],
    warn: &dyn Fn(&str),
) -> PluginSettings {
    match marketplace_entries(dir, REINSTALL_HINT) {
        Ok(entries) => {
            let names: Vec<&str> = entries
                .iter()
                .map(|(name, _)| name.as_str())
                .filter(|name| !overridden.contains(name))
                .collect();

            if names.is_empty() {
                PluginSettings::default()
            } else {
                PluginSettings::directory(BUNDLED_MODS_MARKETPLACE, dir, names)
            }
        }
        Err(fault) => {
            warn(&format!(
                "warning: could not load the mods bundled with overbridge: {fault}"
            ));

            PluginSettings::default()
        }
    }
}

/// The overbridge package: `OVERBRIDGE_PACKAGE`, else the folder above the `overbridge` command that holds a plugin marketplace.
#[must_use]
pub fn package_dir(var: &dyn Fn(&str) -> Option<String>) -> Option<PathBuf> {
    if let Some(dir) = var("OVERBRIDGE_PACKAGE").filter(|text| !text.is_empty()) {
        return Some(PathBuf::from(dir));
    }
    let command = var("OVERBRIDGE_TS")
        .filter(|text| !text.is_empty())
        .unwrap_or_else(|| "overbridge".to_owned());
    let program = on_path(&command, var)?;
    let real = fs::canonicalize(program).ok()?;

    real.ancestors()
        .find(|dir| {
            dir.join(".claude-plugin")
                .join("marketplace.json")
                .is_file()
        })
        .map(Path::to_path_buf)
}

/// `name` as a path, or the first executable of that name on `PATH`.
#[must_use]
pub fn on_path(name: &str, var: &dyn Fn(&str) -> Option<String>) -> Option<PathBuf> {
    if name.contains('/') {
        return Some(PathBuf::from(name));
    }

    std::env::split_paths(&var("PATH")?)
        .map(|dir| dir.join(name))
        .find(|candidate| candidate.is_file())
}

/// Where the plugins come from.
#[derive(Clone, Copy, Debug)]
pub struct PluginSources<'src> {
    /// The installed overbridge package.
    pub package: &'src Path,
    /// The user's mods folder.
    pub mods: &'src Path,
    /// Whether the mods bundled with the package load (the root config's `bundled-mods`).
    pub bundled: bool,
}

/// What a workspace Claude loads: the overbridge plugins, the user's mods, then the bundled mods the user did not override.
#[must_use]
pub fn workspace_plugin_settings(
    sources: &PluginSources<'_>,
    warn: &dyn Fn(&str),
) -> PluginSettings {
    let base = plugin_settings(sources.package);
    let mods = mods_settings(sources.mods, warn);
    let bundled = if sources.bundled {
        bundled_mods_settings(&sources.package.join("mods"), &mods.user_mod_names(), warn)
    } else {
        PluginSettings::default()
    };

    base.merged(&mods).merged(&bundled)
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::fs;
    use std::path::Path;

    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use serde_json::json;

    use super::{
        PluginSources, mods_dir, mods_settings, plugin_settings, workspace_plugin_settings,
    };

    fn marketplace(dir: &Path, name: &str, plugins: &[&str]) {
        let listed: Vec<_> = plugins
            .iter()
            .map(|plugin| json!({ "name": plugin, "source": format!("./{plugin}") }))
            .collect();
        fs::create_dir_all(dir.join(".claude-plugin")).unwrap();
        fs::write(
            dir.join(".claude-plugin/marketplace.json"),
            json!({ "name": name, "plugins": listed }).to_string(),
        )
        .unwrap();
    }

    #[rstest]
    #[case(None, None, "/h/.claude/mods")]
    #[case(None, Some("/cfg"), "/cfg/mods")]
    #[case(Some("~"), None, "/h")]
    #[case(Some("~/m"), None, "/h/m")]
    #[case(Some("/abs/m"), None, "/abs/m")]
    #[case(Some("rel/m"), None, "/r/rel/m")]
    fn the_mods_folder_follows_the_root_config(
        #[case] configured: Option<&str>,
        #[case] claude_config: Option<&str>,
        #[case] want: &str,
    ) {
        assert_eq!(
            mods_dir(configured, Path::new("/h"), claude_config, Path::new("/r")),
            Path::new(want)
        );
    }

    #[test]
    fn the_package_plugins_are_registered_as_a_directory_and_all_enabled() {
        let package = tempfile::tempdir().unwrap();
        marketplace(
            package.path(),
            "overbridge",
            &["overbridge", "overbridge-review"],
        );

        assert_eq!(
            plugin_settings(package.path()).to_json(),
            json!({
                "extraKnownMarketplaces": { "overbridge": { "source": { "source": "directory", "path": package.path().display().to_string() } } },
                "enabledPlugins": { "overbridge@overbridge": true, "overbridge-review@overbridge": true },
            })
        );
    }

    #[test]
    fn a_package_without_a_marketplace_has_no_plugins() {
        let package = tempfile::tempdir().unwrap();

        assert_eq!(plugin_settings(package.path()).to_json(), json!({}));
    }

    #[test]
    fn a_user_mod_wins_over_a_bundled_mod_of_the_same_name() {
        let package = tempfile::tempdir().unwrap();
        let mods = tempfile::tempdir().unwrap();
        marketplace(package.path(), "overbridge", &["overbridge"]);
        marketplace(&package.path().join("mods"), "bundled", &["theme", "panel"]);
        marketplace(mods.path(), "mine", &["theme"]);

        let got = workspace_plugin_settings(
            &PluginSources {
                package: package.path(),
                mods: mods.path(),
                bundled: true,
            },
            &|_| {},
        )
        .to_json();

        assert_eq!(
            got["enabledPlugins"],
            json!({
                "overbridge@overbridge": true,
                "theme@overbridge-mods": true,
                "panel@overbridge-bundled-mods": true,
            })
        );
        assert_eq!(
            got["extraKnownMarketplaces"]
                .as_object()
                .map(|map| map.keys().cloned().collect::<Vec<_>>()),
            Some(vec![
                "overbridge".to_owned(),
                "overbridge-mods".to_owned(),
                "overbridge-bundled-mods".to_owned()
            ])
        );
    }

    #[test]
    fn a_marketplace_that_is_not_json_warns_and_loads_no_mods() {
        let mods = tempfile::tempdir().unwrap();
        fs::create_dir_all(mods.path().join(".claude-plugin")).unwrap();
        fs::write(mods.path().join(".claude-plugin/marketplace.json"), "{").unwrap();
        let warned = RefCell::new(Vec::new());

        let got = mods_settings(mods.path(), &|text| {
            warned.borrow_mut().push(text.to_owned());
        });

        assert_eq!(got.to_json(), json!({}));
        let lines = warned.borrow();
        assert_eq!(lines.len(), 1);
        assert!(
            lines[0].starts_with("warning: could not load the Claude Code mods: ")
                && lines[0].ends_with("; delete it and run 'overbridge mods update' to rebuild it"),
            "{lines:?}"
        );
    }

    #[test]
    fn bundled_mods_stay_out_when_the_root_config_turns_them_off() {
        let package = tempfile::tempdir().unwrap();
        let mods = tempfile::tempdir().unwrap();
        marketplace(&package.path().join("mods"), "bundled", &["panel"]);

        let got = workspace_plugin_settings(
            &PluginSources {
                package: package.path(),
                mods: mods.path(),
                bundled: false,
            },
            &|_| {},
        );

        assert_eq!(got.to_json(), json!({}));
    }
}
