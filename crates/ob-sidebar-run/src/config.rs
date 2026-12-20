//! The root config as the sidebar reads it (`cachedRootLayers`, `configuredDecorators` and `configuredWorkingHours` of `src/config-read.ts`).

use std::collections::HashMap;
use std::path::PathBuf;

use ob_config::{RootLayers, load_config_file, load_root_layers, parse_yaml};
use ob_section::{Reload, Scope, Section};
use ob_units::{Duration, Millis};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::decorators::Spec;

/// How long one read of the root config is kept.
const CACHE_MS: f64 = 30_000.0;

/// The list the sidebar's own cards are.
const WORKSPACES: &str = "workspaces";

/// Epoch milliseconds.
type Clock<'a> = dyn Fn() -> f64 + 'a;

/// One read of the config and when it was made; none inside when the config is missing or broken.
type Cached = (f64, Option<RootLayers>);

/// One read of a workspace's idle-days threshold and when it was made.
type IdleRead = (f64, Option<f64>);

/// The `sidebar-run:` config section: the tunables of the terminal sidebar's host. Only the root `config.yml` sets it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case", deny_unknown_fields, default)]
pub struct SidebarRunSection {
    /// The ping a pane sends the server so it stays up (and starts, when it is down) while a sidebar is open.
    pub presence: PresenceSection,
}

/// How often a pane pings the server, and how long it waits for the answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case", deny_unknown_fields, default)]
pub struct PresenceSection {
    /// Least time between two pings. A pane pings on its first poll, then at most this often.
    pub every: Duration,
    /// How long one ping waits for the server before it counts as unanswered and a start is tried.
    pub timeout: Duration,
}

impl Default for PresenceSection {
    fn default() -> Self {
        Self {
            every: Duration::from(Millis::from(10_000)),
            timeout: Duration::from(Millis::from(5_000)),
        }
    }
}

impl Section for SidebarRunSection {
    const NAME: &'static str = "sidebar-run";
    const RELOAD: Reload = Reload::Restart;
    const SCOPE: Scope = Scope::Root;
    const ENV: bool = false;
}

/// The root `config.yml`, read at most every 30 s; a missing or broken file gives no decorators and no working hours, and the
/// other readers of it report the break.
pub struct RootConfig<'a> {
    file: PathBuf,
    now_ms: Box<Clock<'a>>,
    cache: Option<Cached>,
    idle: HashMap<String, IdleRead>,
}

impl std::fmt::Debug for RootConfig<'_> {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("RootConfig")
            .field("file", &self.file)
            .finish_non_exhaustive()
    }
}

impl<'a> RootConfig<'a> {
    /// The config at `file`.
    #[must_use]
    pub fn new(file: PathBuf, now_ms: Box<Clock<'a>>) -> Self {
        Self {
            file,
            now_ms,
            cache: None,
            idle: HashMap::new(),
        }
    }

    fn layers(&mut self) -> Option<&RootLayers> {
        let now = (self.now_ms)();
        let fresh = self
            .cache
            .as_ref()
            .is_some_and(|(at, _)| now >= *at && now - *at <= CACHE_MS);

        if !fresh {
            self.cache = Some((now, load_root_layers(&self.file).ok()));
        }

        self.cache.as_ref().and_then(|(_, read)| read.as_ref())
    }

    /// The decorators that decorate the workspaces list, in config order.
    pub fn decorators(&mut self) -> Vec<Spec> {
        let Some(Value::Array(all)) = self
            .layers()
            .and_then(|layers| layers.to_json().get("decorators"))
        else {
            return Vec::new();
        };

        all.iter().filter_map(spec_of).collect()
    }

    /// The `sidebar-run` section; the defaults when the config is missing, broken or names the section wrongly.
    #[must_use]
    pub fn section(&self) -> SidebarRunSection {
        std::fs::read_to_string(&self.file)
            .ok()
            .and_then(|text| parse_yaml(&text, "config.yml").ok())
            .and_then(|top| SidebarRunSection::load(&top).ok())
            .unwrap_or_default()
    }

    /// The configured working hours, as the limits rows read them.
    pub fn working_hours(&mut self) -> Option<Value> {
        self.layers()
            .and_then(|layers| layers.to_json().get("workingHours"))
            .cloned()
    }

    /// The smallest `icebox.idle-days` among the repos of `ws` (each `(name, worktree)`); a repo whose config cannot be read
    /// adds nothing. Kept 30 s per workspace; `repos` is asked only when the kept answer is stale.
    pub fn idle_days(
        &mut self,
        ws: &str,
        repos: impl FnOnce() -> Vec<(String, PathBuf)>,
    ) -> Option<f64> {
        let now = (self.now_ms)();

        if let Some((at, kept)) = self.idle.get(ws)
            && now >= *at
            && now - *at <= CACHE_MS
        {
            return *kept;
        }
        let found = self
            .layers()
            .and_then(|layers| smallest_idle_days(layers, &repos()));

        self.idle.insert(ws.to_owned(), (now, found));

        found
    }
}

fn smallest_idle_days(layers: &RootLayers, repos: &[(String, PathBuf)]) -> Option<f64> {
    repos
        .iter()
        .filter_map(|(repo, tree)| {
            let config =
                load_config_file(&tree.join("overbridge.yml"), Some(repo), layers, None).ok()?;

            config.get("icebox")?.get("idleDays")?.as_f64()
        })
        .min_by(f64::total_cmp)
}

fn spec_of(raw: &Value) -> Option<Spec> {
    let names_workspaces = raw
        .get("lists")
        .and_then(Value::as_array)
        .is_none_or(|lists| lists.iter().any(|name| name.as_str() == Some(WORKSPACES)));

    names_workspaces.then_some(())?;

    Some(Spec {
        id: raw.get("id")?.as_str()?.to_owned(),
        timeout_seconds: raw.get("timeoutSeconds")?.as_u64()?,
        refresh_seconds: raw.get("refreshSeconds")?.as_u64()?,
        groups: raw
            .get("groups")
            .and_then(Value::as_array)
            .map_or_default(|names| {
                names
                    .iter()
                    .filter_map(|name| name.as_str().map(str::to_owned))
                    .collect()
            }),
    })
}
