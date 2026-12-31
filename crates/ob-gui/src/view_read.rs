//! What a view of one workspace last read.

use ob_gui_views::FetchError;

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

pub(crate) fn parsed<T: serde::de::DeserializeOwned>(
    body: &Result<String, FetchError>,
) -> Result<T, String> {
    body.as_ref()
        .map_err(ToString::to_string)
        .and_then(|text| serde_json::from_str(text).map_err(|error| format!("Bad reply: {error}")))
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
