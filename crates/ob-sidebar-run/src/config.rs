//! The root config as the sidebar reads it (`cachedRootLayers`, `configuredDecorators` and `configuredWorkingHours` of `src/config-read.ts`).

use std::path::PathBuf;

use ob_config::load_root_layers;
use serde_json::Value;

use crate::decorators::Spec;

/// How long one read of the root config is kept.
const CACHE_MS: f64 = 30_000.0;

/// The list the sidebar's own cards are.
const WORKSPACES: &str = "workspaces";

/// Epoch milliseconds.
type Clock<'a> = dyn Fn() -> f64 + 'a;

/// One read of the config and when it was made; none inside when the config is missing or broken.
type Cached = (f64, Option<Value>);

/// The root `config.yml`, read at most every 30 s; a missing or broken file gives no decorators and no working hours, and the
/// other readers of it report the break.
pub struct RootConfig<'a> {
    file: PathBuf,
    now_ms: Box<Clock<'a>>,
    cache: Option<Cached>,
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
        }
    }

    fn layers(&mut self) -> Option<&Value> {
        let now = (self.now_ms)();
        let fresh = self
            .cache
            .as_ref()
            .is_some_and(|(at, _)| now >= *at && now - *at <= CACHE_MS);

        if !fresh {
            let read = load_root_layers(&self.file)
                .ok()
                .map(|layers| layers.to_json().clone());

            self.cache = Some((now, read));
        }

        self.cache.as_ref().and_then(|(_, read)| read.as_ref())
    }

    /// The decorators that decorate the workspaces list, in config order.
    pub fn decorators(&mut self) -> Vec<Spec> {
        let Some(Value::Array(all)) = self.layers().and_then(|layers| layers.get("decorators"))
        else {
            return Vec::new();
        };

        all.iter().filter_map(spec_of).collect()
    }

    /// The configured working hours, as the limits rows read them.
    pub fn working_hours(&mut self) -> Option<Value> {
        self.layers()
            .and_then(|layers| layers.get("workingHours"))
            .cloned()
    }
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
    })
}
