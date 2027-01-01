use serde::{Deserialize, Serialize};

use super::Figure;

wire_enum! {
    ViewName {
        Queue => "queue",
        Runs => "runs",
        Targets => "targets",
        Commands => "commands",
        Bash => "bash",
        Repl => "repl",
        Tools => "tools",
    }
}

wire_enum! {
    #[derive(PartialOrd, Ord)]
    Grouping {
        Exact => "exact",
        Close => "close",
        Target => "target",
    }
}

wire_enum! {
    Tone {
        Plain => "plain",
        Ok => "ok",
        Failed => "failed",
        Running => "running",
        Warn => "warn",
        Muted => "muted",
    }
}

wire_enum! {
    CheckOutcome {
        Passed => "passed",
        Failed => "failed",
        NeverRan => "never-ran",
        TimedOut => "timed-out",
        Stalled => "stalled",
        Killed => "killed",
        MissingTool => "missing-tool",
        Reused => "reused",
        Replayed => "replayed",
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct Column {
    pub label: String,
    pub numeric: bool,
    pub starts_asc: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(untagged)]
pub enum SortValue {
    Number(Figure),
    Text(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct Row {
    pub key: String,
    pub cells: Vec<String>,
    pub sort: Vec<Option<SortValue>>,
    pub tone: Tone,
    pub running: bool,
    pub failed: bool,
    pub retried: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chars: Option<Figure>,
    /// How a finished check ended; other rows have none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outcome: Option<CheckOutcome>,
    /// A target's own history, on the targets view.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub series: Option<TargetSeries>,
    /// How the row's runs were grouped, on the commands view.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<Grouping>,
    /// How the row's run times are spread, on the commands view.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spread: Option<Spread>,
}

/// One group's checks over `from`..`to` (epoch ms), oldest first: run times of the passed ones,
/// load of all of them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct Spread {
    pub from: i64,
    pub to: i64,
    pub mean_ms: Vec<Option<Figure>>,
    pub p90_ms: Vec<Option<Figure>>,
    /// Mean 1-minute load the runs started under, in percent of the cores.
    pub load: Vec<Option<Figure>>,
    /// How many runs took each span of time, shortest first.
    pub bins: Vec<Bin>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct Bin {
    pub label: String,
    pub runs: u32,
}

/// One target's finished checks over `from`..`to` (epoch ms) in equal buckets, oldest first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct TargetSeries {
    pub from: i64,
    pub to: i64,
    /// Mean run time of the runs that passed or failed.
    pub run_ms: Vec<Option<Figure>>,
    /// Percent of those runs that did not pass.
    pub failed: Vec<Option<Figure>>,
    pub runs: Vec<Option<Figure>>,
    /// Tests the tool counted, per run.
    pub tests: Vec<Option<Figure>>,
}

/// Finished checks over `from`..`to` (epoch ms) in equal buckets, oldest first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct Trends {
    pub from: i64,
    pub to: i64,
    /// Cores busy on average.
    pub cpu: Vec<Option<Figure>>,
    /// Peak bytes of the largest check running.
    pub memory: Vec<Option<Figure>>,
    /// Checks waiting on average.
    pub waiting: Vec<Option<Figure>>,
    /// Percent of one GPU busy on average; none everywhere without a reading.
    #[serde(default)]
    pub gpu: Vec<Option<Figure>>,
    /// Mean run time of the checks that ended.
    pub run_ms: Vec<Option<Figure>>,
    /// `cpu`, `gpu` and `waiting` split by check class, largest first; a sixth entry sums the rest.
    #[serde(default)]
    pub by_kind: Vec<Split>,
    /// The same split by workspace.
    #[serde(default)]
    pub by_workspace: Vec<Split>,
}

/// One group's part of each bucket, 0 where it has none.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct Split {
    pub label: String,
    pub cpu: Vec<Figure>,
    #[serde(default)]
    pub gpu: Vec<Figure>,
    pub waiting: Vec<Figure>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct Checks {
    pub view: ViewName,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window: Option<String>,
    pub columns: Vec<Column>,
    pub rows: Vec<Row>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clear: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fault: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trends: Option<Trends>,
}
