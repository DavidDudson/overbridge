//! What can dock over the diff's side of the split, and what the Tasks panel last read.

use ob_proto::gui::TaskStatus;
use serde::{Deserialize, Serialize};

/// A panel in the diff's place. It stays up across workspaces until hidden.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Docked {
    Tasks,
}

/// The list of one workspace, as last read.
#[derive(Debug, Default)]
pub(crate) struct TasksRead {
    ws: String,
    status: Option<TaskStatus>,
}

impl TasksRead {
    pub(crate) fn of(&self, ws: &str) -> Option<&TaskStatus> {
        self.status.as_ref().filter(|_| self.ws == ws)
    }

    /// Keeps a list; false when it changes nothing drawn.
    pub(crate) fn keep(&mut self, ws: &str, status: TaskStatus) -> bool {
        if self.of(ws) == Some(&status) {
            return false;
        }
        ws.clone_into(&mut self.ws);
        self.status = Some(status);
        true
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn a_list_is_kept_for_its_workspace_and_says_when_it_changed() {
        let mut tasks = TasksRead::default();
        let status: TaskStatus = serde_json::from_str(
            r#"{"ws":"a","left":[],"blocked":[],"acs":{"met":[],"skipped":[],"open":[]}}"#,
        )
        .expect("a status");

        let changed = [
            tasks.keep("a", status.clone()),
            tasks.keep("a", status.clone()),
        ];

        assert_eq!(
            (changed, tasks.of("a"), tasks.of("b")),
            ([true, false], Some(&status), None)
        );
    }
}
