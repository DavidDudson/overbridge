//! A repo's `diff` settings, as the focused diff reads them: one reader for the CLI and obd.

use std::path::Path;

use ob_config::Json;
use serde_json::Value;

use ob_env::Env;

/// The repo's `diff` settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    pub generated: Vec<String>,
    pub context: u32,
    pub relaxed: u32,
    /// `diff.matters.paths`: globs whose changes always matter.
    pub matters_paths: Vec<String>,
    /// `diff.matters.off`: ids of the syntax rules switched off.
    pub matters_off: Vec<String>,
}

impl Settings {
    /// What a config that does not load gives, so a bad config never hides a diff.
    #[must_use]
    pub const fn defaults() -> Self {
        Self {
            generated: Vec::new(),
            context: 1,
            relaxed: 3,
            matters_paths: Vec::new(),
            matters_off: Vec::new(),
        }
    }

    fn of(config: &Json) -> Option<Self> {
        let count = |key: &str, kept: u32| {
            config
                .pointer(&format!("/diff/{key}"))
                .map_or(Some(kept), |number| {
                    number.as_u64().and_then(|count| u32::try_from(count).ok())
                })
        };
        let strings = |pointer: &str| {
            config
                .pointer(pointer)
                .and_then(Value::as_array)
                .map_or_else(Vec::new, |list| {
                    list.iter()
                        .filter_map(|item| item.as_str().map(str::to_owned))
                        .collect()
                })
        };

        Some(Self {
            generated: strings("/diff/generated"),
            matters_paths: strings("/diff/matters/paths"),
            matters_off: strings("/diff/matters/off"),
            context: count("context", 1)?,
            relaxed: count("relaxedContext", 3)?,
        })
    }
}

/// The repo's diff settings under the root and owner layers (the defaults when there are none); the
/// defaults when its config does not load, so a bad config never hides a diff.
#[must_use]
pub fn settings_for(
    env: &Env,
    layers: Option<&ob_config::RootLayers>,
    dir: &Path,
    repo: &str,
) -> Settings {
    let Some(layers) = layers else {
        return Settings::defaults();
    };
    let owner = ob_env::repos::owner_of(env, layers.to_json(), repo)
        .flatten()
        .or_else(|| {
            repo.split_once('/')
                .map(|(owner, _)| owner.to_ascii_lowercase())
        });

    ob_config::load_config_file(
        &dir.join("overbridge.yml"),
        Some(repo),
        layers,
        owner.as_deref(),
    )
    .ok()
    .and_then(|config| Settings::of(&config))
    .unwrap_or_else(Settings::defaults)
}
