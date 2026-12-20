//! The branch and base topology each style calls for, as an ordered list of steps a skill or command carries out.

use serde::Serialize;

use crate::config::Style;
use crate::plan::Plan;

/// One action that builds the stack.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "op", rename_all = "kebab-case")]
pub enum Step {
    /// `git branch <name> <base>`: a branch cut from `base`.
    CreateBranch {
        /// The new branch.
        name: String,
        /// What it starts from.
        base: String,
    },
    /// `gh stack init` on the first layer's branch, or `gh stack add` for a later one.
    GhStackLayer {
        /// The layer's branch.
        name: String,
    },
    /// `gh stack submit`: push every layer and open or update the linked PRs.
    GhStackSubmit,
    /// Open or retarget a PR for `branch` onto `base`.
    OpenPr {
        /// The PR's head.
        branch: String,
        /// The PR's base.
        base: String,
    },
    /// Merge or rebase the default branch into `branch`: the stackless way to take its conflicts.
    SyncTrunk {
        /// The branch to bring up to date.
        branch: String,
    },
}

/// The steps for `plan` under `style`, with `trunk` as the default branch. Layers that are siblings or that
/// `style` does not stack are cut from `trunk`; the rest from the branch of their parent.
#[must_use]
pub fn steps(style: Style, trunk: &str, plan: &Plan) -> Vec<Step> {
    let mut out = Vec::new();
    let mut stacked = false;

    for (at, pr) in plan.prs.iter().enumerate() {
        let parent = pr
            .parent
            .and_then(|index| plan.prs.get(index))
            .map(|found| found.branch.as_str());
        let base = parent.unwrap_or(trunk).to_owned();
        let name = pr.branch.clone();
        let in_stack = pr.parent.is_some() || plan.prs.iter().any(|other| other.parent == Some(at));

        match style {
            Style::GhStack if in_stack => {
                stacked = true;
                out.push(Step::GhStackLayer { name });
            }
            Style::GhStack | Style::Branch => {
                out.push(Step::CreateBranch {
                    name: name.clone(),
                    base: base.clone(),
                });
                out.push(Step::OpenPr { branch: name, base });
            }
            Style::None => {
                out.push(Step::CreateBranch {
                    name: name.clone(),
                    base: trunk.to_owned(),
                });
                out.push(Step::SyncTrunk {
                    branch: name.clone(),
                });
                out.push(Step::OpenPr {
                    branch: name,
                    base: trunk.to_owned(),
                });
            }
        }
    }

    if stacked {
        out.push(Step::GhStackSubmit);
    }

    out
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;
    use crate::config::{Intensity, OnDepth, StackSection, Thresholds};
    use crate::plan::{Change, plan};
    use crate::policy::Policy;

    fn built(style: Style, independent_middle: bool) -> Vec<Step> {
        let policy = Policy::of(&StackSection {
            style,
            max_depth: 0,
            on_depth: OnDepth::Squash,
            intensity: Intensity::Off,
            thresholds: Thresholds {
                siblings: Some(true),
                ..Thresholds::default()
            },
        });
        let layer = |name: &str, independent: bool| Change {
            branch: name.to_owned(),
            lines: 300,
            files: 5,
            independent,
        };
        let layers = [
            layer("a", false),
            layer("b", independent_middle),
            layer("c", false),
        ];

        steps(style, "main", &plan(&policy, &layers))
    }

    fn create(name: &str, base: &str) -> Step {
        Step::CreateBranch {
            name: name.to_owned(),
            base: base.to_owned(),
        }
    }

    fn open(branch: &str, base: &str) -> Step {
        Step::OpenPr {
            branch: branch.to_owned(),
            base: base.to_owned(),
        }
    }

    fn layer(name: &str) -> Step {
        Step::GhStackLayer {
            name: name.to_owned(),
        }
    }

    #[rstest]
    #[case::gh_stack(Style::GhStack, false, vec![layer("a"), layer("b"), layer("c"), Step::GhStackSubmit])]
    #[case::branch(Style::Branch, false, vec![
        create("a", "main"), open("a", "main"),
        create("b", "a"), open("b", "a"),
        create("c", "b"), open("c", "b"),
    ])]
    #[case::none(Style::None, false, vec![
        create("a", "main"), Step::SyncTrunk { branch: "a".into() }, open("a", "main"),
        create("b", "main"), Step::SyncTrunk { branch: "b".into() }, open("b", "main"),
        create("c", "main"), Step::SyncTrunk { branch: "c".into() }, open("c", "main"),
    ])]
    #[case::gh_stack_with_a_sibling(Style::GhStack, true, vec![
        layer("a"), create("b", "main"), open("b", "main"), layer("c"), Step::GhStackSubmit,
    ])]
    #[case::branch_with_a_sibling(Style::Branch, true, vec![
        create("a", "main"), open("a", "main"),
        create("b", "main"), open("b", "main"),
        create("c", "a"), open("c", "a"),
    ])]
    fn each_style_builds_its_base_topology(
        #[case] style: Style,
        #[case] independent_middle: bool,
        #[case] want: Vec<Step>,
    ) {
        assert_eq!(built(style, independent_middle), want);
    }
}
