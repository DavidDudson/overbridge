//! Stack behaviour: how stacks are built (`style`), how deep they go (`max-depth`) and how hard to push work into them (`intensity`).

mod config;
mod plan;
mod policy;
mod steps;

pub use config::{Intensity, OnDepth, StackSection, Style, Thresholds};
pub use plan::{Change, Plan, Pr, plan};
pub use policy::Policy;
pub use steps::{Step, steps};
