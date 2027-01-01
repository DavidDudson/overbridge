//! What `top menu` offers for a workspace: its links, apps, editor and configured buttons. Pure: no clock and no files.

mod menu;
mod model;

pub use menu::{Press, button_url, custom_labels, editor_command, ide_or_editor, presses};
pub use model::{App, AppStatus, Custom, Ide, Link, Project, Side, Snapshot};

/// Why something could not be read or started.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure(pub String);

impl std::fmt::Display for Failure {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.write_str(&self.0)
    }
}
