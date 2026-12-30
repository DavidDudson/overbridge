//! Whether a worktree changed since it was last looked at.

#[cfg(target_os = "linux")]
mod inotify;
#[cfg(target_os = "linux")]
mod outside;
#[cfg(target_os = "linux")]
pub use inotify::Signal;

/// Without inotify there is no signal that is complete when a read asks, so every read goes to git.
#[cfg(not(target_os = "linux"))]
#[derive(Debug, Clone, Copy, Default)]
pub struct Signal(());

#[cfg(not(target_os = "linux"))]
impl Signal {
    pub const fn stamp(&self, _git: &impl crate::Git, _worktree: &std::path::Path) -> Option<u64> {
        None
    }

    #[must_use]
    pub const fn watches(&self) -> usize {
        0
    }
}
