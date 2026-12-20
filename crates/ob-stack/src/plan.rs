//! From measured layers to a PR plan: what stays one PR, what merges into a neighbour, what must split, what is a
//! sibling on the default branch and where the depth cap bites.

use serde::Serialize;

use crate::config::{Intensity, OnDepth, Style};
use crate::policy::Policy;

/// One piece of work as the author split it: a branch and how big it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    /// The branch the layer lives on.
    pub branch: String,
    /// Changed lines, added plus removed.
    pub lines: u32,
    /// Files touched.
    pub files: u32,
    /// Whether it can land without the layers before it.
    pub independent: bool,
}

/// One PR of the plan.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub struct Pr {
    /// The branch the PR is opened from.
    pub branch: String,
    /// Branches squashed into this one, as commits.
    pub absorbed: Vec<String>,
    /// Changed lines.
    pub lines: u32,
    /// Files touched.
    pub files: u32,
    /// Whether it can land without the PRs before it.
    pub independent: bool,
    /// Index of the PR this one is based on; none is the default branch.
    pub parent: Option<usize>,
    /// The PR is over a size limit and must be split before it ships.
    pub split: bool,
}

/// What to build.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub struct Plan {
    /// The PRs, bottom first.
    pub prs: Vec<Pr>,
    /// Why the plan differs from the layers given.
    pub notes: Vec<String>,
    /// Set when the plan cannot be built: the stack would pass `max-depth` and `on-depth` is `refuse`.
    pub refused: Option<String>,
}

fn join(into: &mut Pr, from: Pr) {
    into.absorbed.push(from.branch);
    into.absorbed.extend(from.absorbed);
    into.lines = into.lines.saturating_add(from.lines);
    into.files = into.files.max(from.files);
    into.independent &= from.independent;
}

/// Everything in one PR when it is small enough: the layers become commits.
fn collapse(policy: &Policy, prs: &mut Vec<Pr>, notes: &mut Vec<String>) {
    let total = prs.iter().fold(0_u32, |sum, pr| sum.saturating_add(pr.lines));
    let widest = prs.iter().map(|pr| pr.files).max().unwrap_or(0);
    let fits = policy.single_pr_lines > 0
        && total <= policy.single_pr_lines
        && (policy.max_files == 0 || widest <= policy.max_files);

    if prs.len() < 2 || !fits {
        return;
    }
    notes.push(format!(
        "{total} changed lines fit one PR (single-pr-lines {}): keep {} commits in one PR",
        policy.single_pr_lines,
        prs.len()
    ));
    let rest = prs.split_off(1);

    if let Some(head) = prs.first_mut() {
        for pr in rest {
            join(head, pr);
        }
    }
}

/// Layers under `min-lines` join the one below them; the first joins the one above.
fn merge_small(policy: &Policy, prs: &mut Vec<Pr>, notes: &mut Vec<String>) {
    while prs.len() > 1
        && policy.min_lines > 0
        && let Some(at) = prs.iter().position(|pr| pr.lines < policy.min_lines)
    {
        let gone = prs.remove(at);
        let into = at.saturating_sub(1);
        let into_branch = prs.get(into).map_or_default(|pr| pr.branch.clone());

        notes.push(format!(
            "{} has {} lines, under min-lines {}: merged into {into_branch}",
            gone.branch, gone.lines, policy.min_lines
        ));

        if let Some(pr) = prs.get_mut(into) {
            join(pr, gone);
        }
    }
}

/// Whether PR `at` stacks on the one before it: not a sibling, and the style stacks at all.
fn chained(policy: &Policy, prs: &[Pr], at: usize) -> bool {
    policy.style != Style::None
        && (at == 0 || !(policy.siblings && prs.get(at).is_some_and(|pr| pr.independent)))
}

/// Squash the layers past `max-depth` into the top allowed one, or say why not.
fn cap_depth(policy: &Policy, prs: &mut Vec<Pr>, notes: &mut Vec<String>) -> Option<String> {
    let chain: Vec<usize> = (0..prs.len())
        .filter(|&at| chained(policy, prs, at))
        .collect();
    let keep = usize::try_from(policy.max_depth).unwrap_or(usize::MAX);

    if policy.max_depth == 0 || chain.len() <= keep {
        return None;
    }

    if policy.on_depth == OnDepth::Refuse {
        return Some(format!(
            "the stack would have {} layers; max-depth is {}",
            chain.len(),
            policy.max_depth
        ));
    }
    let target = chain.get(keep.saturating_sub(1)).copied().unwrap_or(0);
    let mut gone: Vec<Pr> = chain
        .iter()
        .skip(keep)
        .rev()
        .map(|&at| prs.remove(at))
        .collect();

    gone.reverse();
    notes.push(format!(
        "{} layers pass max-depth {}: {} squashed into {}",
        chain.len(),
        policy.max_depth,
        gone.iter()
            .map(|pr| pr.branch.as_str())
            .collect::<Vec<_>>()
            .join(", "),
        prs.get(target).map_or_default(|pr| pr.branch.clone())
    ));

    if let Some(pr) = prs.get_mut(target) {
        for extra in gone {
            join(pr, extra);
        }
    }

    None
}

/// Point each PR at its parent and say which are siblings.
fn link(policy: &Policy, prs: &mut [Pr], notes: &mut Vec<String>) {
    let links: Vec<bool> = (0..prs.len())
        .map(|at| chained(policy, prs, at))
        .collect();
    let mut last: Option<usize> = None;

    for (at, (pr, linked)) in prs.iter_mut().zip(links).enumerate() {
        if linked {
            pr.parent = last;
            last = Some(at);
        } else if at > 0 {
            notes.push(format!(
                "{} is independent: a sibling PR on the default branch",
                pr.branch
            ));
        }
    }
}

/// Flag the PRs over a size limit.
fn flag_splits(policy: &Policy, prs: &mut [Pr], notes: &mut Vec<String>) {
    for pr in prs {
        pr.split = (policy.max_lines > 0 && pr.lines > policy.max_lines)
            || (policy.max_files > 0 && pr.files > policy.max_files);

        if pr.split {
            notes.push(format!(
                "{} has {} lines in {} files, over max-lines {} / max-files {}: split it",
                pr.branch, pr.lines, pr.files, policy.max_lines, policy.max_files
            ));
        }
    }
}

/// The plan for `changes`, bottom first, under `policy`.
#[must_use]
pub fn plan(policy: &Policy, changes: &[Change]) -> Plan {
    let mut notes = Vec::new();
    let mut prs: Vec<Pr> = changes
        .iter()
        .map(|change| Pr {
            branch: change.branch.clone(),
            absorbed: Vec::new(),
            lines: change.lines,
            files: change.files,
            independent: change.independent,
            parent: None,
            split: false,
        })
        .collect();
    let advising = policy.intensity != Intensity::Off;

    if advising {
        collapse(policy, &mut prs, &mut notes);
        merge_small(policy, &mut prs, &mut notes);
    }
    let refused = cap_depth(policy, &mut prs, &mut notes);

    link(policy, &mut prs, &mut notes);

    if advising {
        flag_splits(policy, &mut prs, &mut notes);
    }

    Plan {
        prs,
        notes,
        refused,
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;
    use crate::config::{StackSection, Thresholds};

    fn policy(intensity: Intensity, style: Style, depth: u32, on_depth: OnDepth) -> Policy {
        Policy::of(&StackSection {
            style,
            max_depth: depth,
            on_depth,
            intensity,
            thresholds: Thresholds::default(),
        })
    }

    fn layer(branch: &str, lines: u32, files: u32, independent: bool) -> Change {
        Change {
            branch: branch.to_owned(),
            lines,
            files,
            independent,
        }
    }

    /// Branch, absorbed branches, parent index and split flag of every PR.
    fn shape(plan: &Plan) -> Vec<(String, Vec<String>, Option<usize>, bool)> {
        plan.prs
            .iter()
            .map(|pr| (pr.branch.clone(), pr.absorbed.clone(), pr.parent, pr.split))
            .collect()
    }

    fn row(
        branch: &str,
        absorbed: &[&str],
        parent: Option<usize>,
        split: bool,
    ) -> (String, Vec<String>, Option<usize>, bool) {
        (
            branch.to_owned(),
            absorbed.iter().map(|name| (*name).to_owned()).collect(),
            parent,
            split,
        )
    }

    #[test]
    fn a_small_change_stays_one_pr_with_commits() {
        let got = plan(
            &policy(Intensity::Medium, Style::GhStack, 4, OnDepth::Squash),
            &[
                layer("a", 120, 3, false),
                layer("b", 90, 2, false),
                layer("c", 60, 2, false),
            ],
        );

        assert_eq!(shape(&got), vec![row("a", &["b", "c"], None, false)]);
    }

    #[test]
    fn a_layer_under_the_minimum_joins_its_lower_neighbour() {
        let got = plan(
            &policy(Intensity::Medium, Style::GhStack, 4, OnDepth::Squash),
            &[
                layer("a", 300, 5, false),
                layer("b", 10, 1, false),
                layer("c", 350, 6, false),
            ],
        );

        assert_eq!(
            shape(&got),
            vec![row("a", &["b"], None, false), row("c", &[], Some(0), false)]
        );
    }

    #[test]
    fn a_tiny_first_layer_joins_the_next_one() {
        let got = plan(
            &policy(Intensity::Medium, Style::GhStack, 4, OnDepth::Squash),
            &[layer("a", 5, 1, false), layer("b", 500, 6, false)],
        );

        assert_eq!(shape(&got), vec![row("b", &["a"], None, false)]);
    }

    #[rstest]
    #[case::lines(900, 5)]
    #[case::files(300, 30)]
    fn an_oversize_layer_must_split(#[case] lines: u32, #[case] files: u32) {
        let got = plan(
            &policy(Intensity::Medium, Style::GhStack, 4, OnDepth::Squash),
            &[layer("a", 300, 5, false), layer("b", lines, files, false)],
        );

        assert_eq!(
            shape(&got),
            vec![row("a", &[], None, false), row("b", &[], Some(0), true)]
        );
    }

    #[test]
    fn independent_work_is_a_sibling_when_siblings_are_on() {
        let layers = [
            layer("a", 300, 5, false),
            layer("b", 300, 5, true),
            layer("c", 300, 5, false),
        ];
        let on = plan(
            &policy(Intensity::Medium, Style::GhStack, 4, OnDepth::Squash),
            &layers,
        );
        let off = plan(
            &policy(Intensity::Low, Style::GhStack, 4, OnDepth::Squash),
            &layers,
        );

        assert_eq!(
            shape(&on),
            vec![
                row("a", &[], None, false),
                row("b", &[], None, false),
                row("c", &[], Some(0), false)
            ]
        );
        assert_eq!(
            shape(&off),
            vec![
                row("a", &[], None, false),
                row("b", &[], Some(0), false),
                row("c", &[], Some(1), false)
            ]
        );
    }

    #[test]
    fn depth_past_the_cap_squashes_into_the_top_allowed_layer() {
        let layers: Vec<Change> = ["a", "b", "c", "d", "e"]
            .map(|name| layer(name, 300, 5, false))
            .to_vec();
        let got = plan(
            &policy(Intensity::Off, Style::GhStack, 3, OnDepth::Squash),
            &layers,
        );

        assert_eq!(
            (shape(&got), got.refused),
            (
                vec![
                    row("a", &[], None, false),
                    row("b", &[], Some(0), false),
                    row("c", &["d", "e"], Some(1), false)
                ],
                None
            )
        );
    }

    #[test]
    fn depth_past_the_cap_is_refused_when_asked() {
        let layers: Vec<Change> = ["a", "b", "c"]
            .map(|name| layer(name, 300, 5, false))
            .to_vec();
        let got = plan(
            &policy(Intensity::Off, Style::Branch, 2, OnDepth::Refuse),
            &layers,
        );

        assert_eq!(
            got.refused.as_deref(),
            Some("the stack would have 3 layers; max-depth is 2")
        );
    }

    #[test]
    fn zero_depth_is_unlimited_and_siblings_do_not_count() {
        let layers: Vec<Change> = ["a", "b", "c", "d", "e", "f"]
            .map(|name| layer(name, 300, 5, false))
            .to_vec();
        let got = plan(
            &policy(Intensity::Off, Style::GhStack, 0, OnDepth::Refuse),
            &layers,
        );

        assert_eq!((got.prs.len(), got.refused), (6, None));

        let mixed = [
            layer("a", 300, 5, false),
            layer("b", 300, 5, true),
            layer("c", 300, 5, true),
            layer("d", 300, 5, false),
        ];
        let capped = plan(
            &policy(Intensity::Medium, Style::GhStack, 2, OnDepth::Refuse),
            &mixed,
        );

        assert_eq!(capped.refused, None);
    }

    #[test]
    fn style_none_bases_every_pr_on_the_default_branch() {
        let got = plan(
            &policy(Intensity::Medium, Style::None, 2, OnDepth::Refuse),
            &[
                layer("a", 300, 5, false),
                layer("b", 300, 5, false),
                layer("c", 300, 5, false),
            ],
        );

        assert_eq!(
            got.prs.iter().map(|pr| pr.parent).collect::<Vec<_>>(),
            vec![None, None, None]
        );
        assert_eq!(got.refused, None);
    }

    #[test]
    fn intensity_off_keeps_the_layers_as_given() {
        let got = plan(
            &policy(Intensity::Off, Style::GhStack, 0, OnDepth::Squash),
            &[layer("a", 3, 1, false), layer("b", 5000, 90, false)],
        );

        assert_eq!(
            (shape(&got), got.notes),
            (
                vec![row("a", &[], None, false), row("b", &[], Some(0), false)],
                Vec::<String>::new()
            )
        );
    }
}
