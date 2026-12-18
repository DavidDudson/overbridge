//! The process records every reader returns and every planner takes.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// One process: its parent, executable name (no path) and state letters (`S`, `R+`, `Z`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Proc {
    pub pid: u32,
    pub ppid: u32,
    pub comm: String,
    pub state: String,
}

/// One process of a group listing: its group, state letters and CPU seconds used so far.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GroupProc {
    pub pgid: u32,
    pub state: String,
    pub cpu_seconds: f64,
}

/// A process with its nice value and one environment variable it started with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnvProc {
    pub pid: u32,
    pub ppid: u32,
    pub comm: String,
    pub state: String,
    pub nice: i32,
    /// Unset when the process has no such variable or its environment cannot be read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub env: Option<String>,
}

/// A process with what a usage view needs: command line, CPU, memory, age and the overbridge variables.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProcInfo {
    pub pid: u32,
    pub ppid: u32,
    pub comm: String,
    /// The command line without the environment macOS appends to it.
    pub command: String,
    /// CPU use as `ps` reports it (macOS: a decaying average); 0 where `/proc` is the source.
    pub cpu_percent: f64,
    pub cpu_seconds: f64,
    pub rss_kb: u64,
    pub elapsed_seconds: f64,
    /// The requested variables the process has, by name.
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    /// Its working directory, only when asked for and readable (never on macOS).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    /// State and nice from `/proc/<pid>/stat`, so a pass that needs them reuses this scan; never serialized, and
    /// `None` from `ps`.
    #[serde(skip)]
    pub proc_state: Option<(String, i32)>,
}

/// The variables `list_proc_info` reads by default: which root, workspace and tab a process belongs to.
pub const PROC_ENV_NAMES: [&str; 3] = ["OVERBRIDGE_ROOT", "OVERBRIDGE_NAME", "OVERBRIDGE_TAB"];
