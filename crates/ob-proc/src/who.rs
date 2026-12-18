//! Whether an agent runs this process.

use crate::read::ProcFs;
use crate::tree::{ancestry, by_pid_of};

/// Whether an agent runs this process: `CLAUDECODE` is set, or an ancestor is `claude` or `agy`.
#[must_use]
pub fn under_agent() -> bool {
    if std::env::var("CLAUDECODE").is_ok_and(|value| !value.is_empty()) {
        return true;
    }
    let Some(procs) = ProcFs::system().and_then(|fs| fs.list_proc_info(&[], false)) else {
        return false;
    };
    let by_pid = by_pid_of(&procs);

    ancestry(&by_pid, std::process::id())
        .iter()
        .any(|proc| proc.comm == "claude" || proc.comm == "agy")
}
