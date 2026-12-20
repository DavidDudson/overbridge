//! Stack behaviour: how stacks are built (`style`), how deep they go (`max-depth`) and how hard to push work into
//! them (`intensity`). The `config` module is the `stack:` section; `policy` resolves it to numbers; `plan` turns
//! measured layers into PRs and `steps` turns those into the branch and base topology a style calls for.

mod config;
mod plan;
mod policy;
mod steps;

pub use config::{Intensity, OnDepth, StackSection, Style, Thresholds};
pub use plan::{Change, Plan, Pr, plan};
pub use policy::Policy;
pub use steps::{Step, steps};
