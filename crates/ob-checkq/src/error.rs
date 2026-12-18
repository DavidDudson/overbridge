//! The typed errors of `ob-checkq`.

/// Why `stop_checks_for` could not clear a workspace's checks.
#[derive(Debug, thiserror::Error)]
pub enum StopError {
    /// A command's process group survived SIGKILL.
    #[error("could not stop {alive} for {ws}; kill it, then retry")]
    Alive {
        /// The workspace whose checks were being stopped.
        ws: String,
        /// The surviving commands, one per check.
        alive: String,
    },
}
