//! One read of the process list, for the commands that run a pass now.

use ob_proc::model::{PROC_ENV_NAMES, ProcInfo};
use ob_proc::{ProcCache, Procs};

/// Every process, or None when the list could not be read.
pub(crate) fn list(runtime: &tokio::runtime::Runtime) -> Option<Vec<ProcInfo>> {
    let mut cache = ProcCache::new(&PROC_ENV_NAMES, true);
    runtime.block_on(Procs::system().list_default_cached(&mut cache))
}
