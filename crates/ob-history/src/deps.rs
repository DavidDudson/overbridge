//! What the views read besides history, handed over by the caller as one JSON file (config and links are the caller's).

use std::collections::BTreeSet;

use serde::Deserialize;
use serde_json::Value;

use crate::ci_prices::RunnerRates;
use crate::ordered::Ordered;
use crate::prices::Prices;
use crate::work_type::Labels;

/// One claimed workspace, for the idle list.
#[derive(Debug, Clone, Deserialize)]
pub struct Claim {
    pub ws: String,
    pub created: Option<String>,
    #[serde(default)]
    pub paused: bool,
}

/// The deps file.
#[derive(Debug, Clone, Deserialize)]
pub struct Deps {
    pub prices: Option<Prices>,
    /// The config's `runner-rates`, for `--by ci`.
    #[serde(rename = "runnerRates", default)]
    pub runner_rates: RunnerRates,
    /// Each workspace's `WorkspaceLinks`, as JSON.
    #[serde(default)]
    pub links: Ordered<Value>,
    #[serde(rename = "maxParallel")]
    pub max_parallel: Option<f64>,
    /// Local time's offset from UTC, for the hour of a check run.
    #[serde(rename = "utcOffsetMinutes", default)]
    pub utc_offset_minutes: f64,
    #[serde(rename = "usageGapMs")]
    pub usage_gap_ms: f64,
    #[serde(rename = "workingHours")]
    pub working_hours: Option<Value>,
    #[serde(rename = "idleDays")]
    pub idle_days: f64,
    #[serde(default)]
    pub claims: Vec<Claim>,
    /// `perf.work-types`: the labels that name each work type, for `--by type`.
    #[serde(rename = "workTypes", default)]
    pub work_types: Labels,
    /// The workspaces `state.json` lists; absent when the caller cannot tell, which counts every one as listed.
    #[serde(default)]
    pub listed: Option<BTreeSet<String>>,
    /// The machine's time zone. Without one, local time is `utc_offset_minutes` from UTC all year.
    #[serde(skip)]
    pub zone: Option<Zone>,
}

/// A time zone as `TZ` names it, the system's own without one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Zone(pub Option<String>);

impl Deps {
    /// The local UTC offset in minutes at `at`.
    #[must_use]
    pub fn offset_at(&self, at: f64) -> f64 {
        self.zone.as_ref().map_or(self.utc_offset_minutes, |zone| {
            let at = u64::try_from(crate::num::to_i64(at)).unwrap_or(0);
            f64::from(ob_time::offset_minutes(zone.0.as_deref(), at))
        })
    }

    #[must_use]
    pub fn lists(&self, ws: &str) -> bool {
        self.listed.as_ref().is_none_or(|names| names.contains(ws))
    }
}
