//! The numbers a `stack:` section resolves to: the intensity preset with each `thresholds` override applied.

use serde::Serialize;

use crate::config::{Intensity, OnDepth, StackSection, Style};

/// What a repo's stack rules come to. A `0` size means that rule is off.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub struct Policy {
    /// How a stack is built.
    pub style: Style,
    /// The most layers of one stack; 0 is unlimited.
    pub max_depth: u32,
    /// What happens past the cap.
    pub on_depth: OnDepth,
    /// The preset the numbers started from.
    pub intensity: Intensity,
    /// At most this many changed lines stays one PR with several commits.
    pub single_pr_lines: u32,
    /// The size a layer aims for.
    pub target_lines: u32,
    /// A layer below this many lines merges into a neighbour.
    pub min_lines: u32,
    /// A layer above this many lines must be split.
    pub max_lines: u32,
    /// A layer above this many files must be split.
    pub max_files: u32,
    /// Independent changes become sibling PRs on the default branch.
    pub siblings: bool,
}

/// One intensity's numbers: single-pr, target, min, max lines, max files, siblings.
const fn preset(level: Intensity) -> (u32, u32, u32, u32, u32, bool) {
    match level {
        Intensity::Off => (0, 0, 0, 0, 0, false),
        Intensity::Low => (800, 600, 20, 1500, 40, false),
        Intensity::Medium => (400, 300, 40, 800, 20, true),
        Intensity::High => (200, 150, 30, 400, 12, true),
    }
}

impl Policy {
    /// The section's preset with its overrides applied.
    #[must_use]
    pub fn of(section: &StackSection) -> Self {
        let (single, target, min, max, files, siblings) = preset(section.intensity);
        let set = &section.thresholds;

        Self {
            style: section.style,
            max_depth: section.max_depth,
            on_depth: section.on_depth,
            intensity: section.intensity,
            single_pr_lines: set.single_pr_lines.unwrap_or(single),
            target_lines: set.target_lines.unwrap_or(target),
            min_lines: set.min_lines.unwrap_or(min),
            max_lines: set.max_lines.unwrap_or(max),
            max_files: set.max_files.unwrap_or(files),
            siblings: set.siblings.unwrap_or(siblings),
        }
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;
    use crate::config::Thresholds;

    #[rstest]
    #[case::off(Intensity::Off, (0, 0, 0, 0, 0, false))]
    #[case::low(Intensity::Low, (800, 600, 20, 1500, 40, false))]
    #[case::medium(Intensity::Medium, (400, 300, 40, 800, 20, true))]
    #[case::high(Intensity::High, (200, 150, 30, 400, 12, true))]
    fn each_intensity_resolves_to_its_numbers(
        #[case] intensity: Intensity,
        #[case] want: (u32, u32, u32, u32, u32, bool),
    ) {
        let got = Policy::of(&StackSection {
            intensity,
            ..StackSection::default()
        });

        assert_eq!(
            (
                got.single_pr_lines,
                got.target_lines,
                got.min_lines,
                got.max_lines,
                got.max_files,
                got.siblings
            ),
            want
        );
    }

    #[test]
    fn an_override_replaces_one_number_and_zero_turns_a_rule_off() {
        let got = Policy::of(&StackSection {
            intensity: Intensity::High,
            thresholds: Thresholds {
                max_lines: Some(0),
                min_lines: Some(5),
                siblings: Some(false),
                ..Thresholds::default()
            },
            ..StackSection::default()
        });

        assert_eq!(
            (got.max_lines, got.min_lines, got.siblings, got.max_files),
            (0, 5, false, 12)
        );
    }
}
