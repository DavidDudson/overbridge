//! What can dock over the diff's side of the split, and what a docked panel last read.

use serde::{Deserialize, Serialize};

/// A panel in the diff's place. It stays up across workspaces until hidden.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Docked {
    Tasks,
    Inbox,
    Feedback,
    Ci,
}

/// The view of one workspace, as last read.
#[derive(Debug)]
pub(crate) struct Read<T> {
    ws: String,
    value: Option<T>,
}

impl<T> Default for Read<T> {
    fn default() -> Self {
        Self {
            ws: String::new(),
            value: None,
        }
    }
}

impl<T: PartialEq> Read<T> {
    pub(crate) fn of(&self, ws: &str) -> Option<&T> {
        self.value.as_ref().filter(|_| self.ws == ws)
    }

    /// Keeps a read; false when it changes nothing drawn.
    pub(crate) fn keep(&mut self, ws: &str, value: T) -> bool {
        if self.of(ws) == Some(&value) {
            return false;
        }
        ws.clone_into(&mut self.ws);
        self.value = Some(value);
        true
    }
}

#[cfg(test)]
mod tests {
    use ob_proto::gui::TaskStatus;
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn a_list_is_kept_for_its_workspace_and_says_when_it_changed() {
        let mut tasks = Read::default();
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
