//! `task status` as a view, with the same rules the CLI sums the list with.

use ob_proto::gui::TaskStatus;
use ob_proto::state::Task;
use serde::Deserialize;

#[derive(Debug, Clone, Deserialize)]
pub struct Input {
    pub ws: String,
    #[serde(default)]
    pub tasks: Vec<Task>,
}

#[must_use]
pub fn tasks(input: &Input) -> TaskStatus {
    ob_task::status(&input.ws, &input.tasks)
}
