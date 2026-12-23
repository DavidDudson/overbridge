//! `task status` as a view: the same rules the CLI sums the list with.

use ob_proto::gui::TaskStatus;
use ob_proto::state::Task;
use serde::Deserialize;

/// The inputs of `GET /view/tasks/<ws>`: the workspace's task list.
#[derive(Debug, Clone, Deserialize)]
pub struct Input {
    pub ws: String,
    #[serde(default)]
    pub tasks: Vec<Task>,
}

/// What the workspace still has to do.
#[must_use]
pub fn tasks(input: &Input) -> TaskStatus {
    ob_task::status(&input.ws, &input.tasks)
}
