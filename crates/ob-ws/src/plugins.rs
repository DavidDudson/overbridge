//! The Claude plugin settings a workspace loads with `--settings`: the overbridge plugins, the user's mods and the mods
//! bundled with overbridge.

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value as Json, json};

const MARKETPLACE_FILE: &str = ".claude-plugin/marketplace.json";

/// The marketplace the user's mods folder declares; mods are enabled as `<name>@overbridge-mods`.
pub const MODS_MARKETPLACE: &str = "overbridge-mods";

/// The marketplace the package's own `mods/` folder declares.
pub const BUNDLED_MODS_MARKETPLACE: &str = "overbridge-bundled-mods";

/// Marketplace and enable settings as Claude reads them; empty when no marketplace is named.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PluginSettings {
    marketplaces: Map<String, Json>,
    enabled: Map<String, Json>,
}

impl PluginSettings {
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

    /// No change when `add` names no marketplace.
    #[must_use]
    pub fn merged(mut self, add: &Self) -> Self {
        if add.marketplaces.is_empty() {
            return self;
        }
        self.marketplaces.extend(add.marketplaces.clone());
        self.enabled.extend(add.enabled.clone());

        self
    }

    /// Keys follow Claude's settings order; none when empty.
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

    #[must_use]
    pub fn to_json(&self) -> Json {
        let mut out = Map::new();
        self.extend_into(&mut out);

        Json::Object(out)
    }

    /// Switches off each of the `off` mods it loads, from either mods marketplace. Explicit, so the person's own
    /// Claude settings cannot turn one back on.
    #[must_use]
    pub fn without(self, off: &[String]) -> Self {
        let named = |key: &str| {
            key.split_once('@').is_some_and(|(name, marketplace)| {
                [MODS_MARKETPLACE, BUNDLED_MODS_MARKETPLACE].contains(&marketplace)
                    && off.iter().any(|mod_name| mod_name == name)
            })
        };
        let enabled = self
            .enabled
            .into_iter()
            .map(|(key, on)| {
                let on = if named(&key) { Json::Bool(false) } else { on };

                (key, on)
            })
            .collect();

        Self { enabled, ..self }
    }

    #[must_use]
    pub fn user_mod_names(&self) -> Vec<&str> {
        let suffix = format!("@{MODS_MARKETPLACE}");

        self.enabled
            .keys()
            .filter_map(|key| key.strip_suffix(suffix.as_str()))
            .collect()
    }
}

#[derive(Debug, thiserror::Error)]
#[error("{file} is not valid JSON ({reason}). {fix}")]
pub(crate) struct MarketplaceFault {
    file: Box<str>,
    reason: Box<str>,
    fix: &'static str,
}

const REBUILD_HINT: &str = "Delete it and run 'overbridge mods update' to rebuild it";

pub(crate) const REINSTALL_HINT: &str = "Reinstall overbridge";

/// The `(name, source)` of each plugin in `dir`'s marketplace.json; none when there is no such file.
pub(crate) fn marketplace_entries(
    dir: &Path,
    fix: &'static str,
) -> Result<Vec<(String, String)>, MarketplaceFault> {
    let file = dir.join(MARKETPLACE_FILE);

    let Ok(text) = fs::read_to_string(&file) else {
        return Ok(Vec::new());
    };
    let parsed: Json = serde_json::from_str(&text).map_err(|fault| MarketplaceFault {
        file: file.display().to_string().into(),
        reason: fault.to_string().into(),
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

/// Empty when the package ships no readable marketplace.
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

/// Root config `mods-dir` (absolute, `~/` or root-relative), else `mods` in Claude's config folder.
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

/// A failure is reported to `warn` and loads none.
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

/// Loaded in place from `dir`, skipping plugins the user installed under the same name.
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

/// The root config's `mods-off`, from its loaded JSON.
#[must_use]
pub fn mods_off(root: &Json) -> Vec<String> {
    root.get("modsOff")
        .and_then(Json::as_array)
        .into_iter()
        .flatten()
        .filter_map(Json::as_str)
        .map(str::to_owned)
        .collect()
}

/// A mod a workspace can load.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModName {
    pub name: String,
    pub bundled: bool,
}

/// The installed mods, then the bundled ones the person did not override; none from a marketplace that does not read.
#[must_use]
pub fn mod_names(mods: &Path, package: Option<&Path>) -> Vec<ModName> {
    let names = |dir: &Path, fix| {
        marketplace_entries(dir, fix)
            .unwrap_or_default()
            .into_iter()
            .map(|(name, _)| name)
    };
    let own: Vec<ModName> = names(mods, REBUILD_HINT)
        .map(|name| ModName {
            name,
            bundled: false,
        })
        .collect();
    let bundled: Vec<ModName> = package
        .into_iter()
        .flat_map(|package| names(&package.join("mods"), REINSTALL_HINT))
        .filter(|name| !own.iter().any(|user| &user.name == name))
        .map(|name| ModName {
            name,
            bundled: true,
        })
        .collect();

    own.into_iter().chain(bundled).collect()
}

/// Where a workspace's last launch records what it left off.
fn launched_off_file(workspace: &Path) -> PathBuf {
    workspace.join(".claude").join("mods-off.json")
}

/// An empty list removes the record, so a workspace no mod is off in carries no file.
///
/// # Errors
/// The file cannot be written or removed.
pub fn record_launched_off(workspace: &Path, off: &[String]) -> std::io::Result<()> {
    let file = launched_off_file(workspace);

    if off.is_empty() {
        return match fs::remove_file(file) {
            Err(fault) if fault.kind() != std::io::ErrorKind::NotFound => Err(fault),
            _ => Ok(()),
        };
    }

    if let Some(parent) = file.parent() {
        fs::create_dir_all(parent)?;
    }

    Ok(ob_fs::write_atomic(
        &file,
        json!(off).to_string().as_bytes(),
    )?)
}

#[must_use]
pub fn launched_off(workspace: &Path) -> Vec<String> {
    fs::read_to_string(launched_off_file(workspace))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

#[derive(Clone, Copy, Debug)]
pub struct PluginSources<'src> {
    pub package: &'src Path,
    pub mods: &'src Path,
    /// Whether the package's bundled mods load (the root config's `bundled-mods`).
    pub bundled: bool,
}

/// The overbridge plugins, the user's mods, then the bundled mods the user did not override.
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
        PluginSources, launched_off, mods_dir, mods_settings, plugin_settings, record_launched_off,
        workspace_plugin_settings,
    };

    #[test]
    fn a_mod_listed_off_stays_listed_but_disabled_in_either_marketplace() {
        let root = tempfile::tempdir().unwrap();
        let (package, mods) = (root.path().join("pkg"), root.path().join("mods"));
        marketplace(&mods, "overbridge-mods", &["panel", "lint"]);
        marketplace(
            &package.join("mods"),
            "overbridge-bundled-mods",
            &["compact"],
        );
        let sources = PluginSources {
            package: &package,
            mods: &mods,
            bundled: true,
        };

        let got = workspace_plugin_settings(&sources, &|_| {})
            .without(&["panel".to_owned(), "compact".to_owned()])
            .to_json();

        assert_eq!(
            got["enabledPlugins"],
            json!({
                "lint@overbridge-mods": true,
                "panel@overbridge-mods": false,
                "compact@overbridge-bundled-mods": false,
            })
        );
    }

    #[test]
    fn the_launch_record_is_read_back_and_removed_when_nothing_is_off() {
        let ws = tempfile::tempdir().unwrap();
        let off = vec!["panel".to_owned()];

        record_launched_off(ws.path(), &off).unwrap();
        assert_eq!(launched_off(ws.path()), off);
        record_launched_off(ws.path(), &[]).unwrap();
        assert_eq!(launched_off(ws.path()), Vec::<String>::new());
    }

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
                && lines[0].ends_with(". Delete it and run 'overbridge mods update' to rebuild it"),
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
