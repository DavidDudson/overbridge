use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// `comm` without a path; `state` letters as `S`, `R+`, `Z`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Proc {
    pub pid: u32,
    pub ppid: u32,
    pub comm: String,
    pub state: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GroupProc {
    pub pgid: u32,
    pub state: String,
    pub cpu_seconds: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GroupSample {
    pub pid: u32,
    pub pgid: u32,
    pub rss_kb: u64,
    pub cpu_seconds: f64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnvProc {
    pub pid: u32,
    pub ppid: u32,
    pub comm: String,
    pub state: String,
    pub nice: i32,
    /// One variable it started with. Unset when the variable is absent or the environment unreadable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub env: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProcInfo {
    pub pid: u32,
    pub ppid: u32,
    pub comm: String,
    /// Without the environment macOS appends.
    pub command: String,
    /// As `ps` reports it (macOS: a decaying average); 0 from `/proc`.
    pub cpu_percent: f64,
    pub cpu_seconds: f64,
    pub rss_kb: u64,
    pub elapsed_seconds: f64,
    #[serde(default)]
    /// The requested variables the process has, by name.
    pub env: BTreeMap<String, String>,
    /// Only when asked for and readable; never on macOS.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    /// State and nice from `stat`, so a pass needing them reuses this scan; never serialized, `None` from `ps`.
    #[serde(skip)]
    pub proc_state: Option<(String, i32)>,
}

/// What `list_proc_info` reads by default: the root, workspace and tab a process belongs to.
pub const PROC_ENV_NAMES: [&str; 3] = ["OVERBRIDGE_ROOT", "OVERBRIDGE_NAME", "OVERBRIDGE_TAB"];
