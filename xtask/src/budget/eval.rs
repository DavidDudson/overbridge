//! The pure comparison of measured numbers with the budget.

use std::fmt;
use std::time::Duration;

use super::model::{Budget, Graph, Measured, Mode};

/// One way the budget is broken.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Violation {
    /// More unique crates than the cap.
    TooManyCrates { measured: usize, max: usize },
    /// A proc-macro crate that is not on the allow-list.
    ProcMacro { name: String },
    /// A clean check slower than the limit (cap plus tolerance).
    CheckTooSlow { median: Duration, limit: Duration },
    /// More unique crates in the GUI graph than its cap.
    GuiTooManyCrates { measured: usize, max: usize },
    /// A proc-macro crate in the GUI graph that is not on its allow-list.
    GuiProcMacro { name: String },
}

impl fmt::Display for Violation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooManyCrates { measured, max } => write!(
                f,
                "unique crates {measured} is over the cap {max}: drop a dependency, or raise max-unique-crates in arch/budget.toml in a reviewed diff"
            ),
            Self::ProcMacro { name } => write!(
                f,
                "proc-macro crate {name} is not allowed: use a plain function or macro_rules!, or add it to proc-macro-allow in arch/budget.toml in a reviewed diff"
            ),
            Self::CheckTooSlow { median, limit } => write!(
                f,
                "clean check took {:.1}s, over the limit {:.1}s: cut a dependency or feature, or raise max-check-seconds in arch/budget.toml in a reviewed diff",
                median.as_secs_f64(),
                limit.as_secs_f64()
            ),
            Self::GuiTooManyCrates { measured, max } => write!(
                f,
                "GUI unique crates {measured} is over the cap {max}: drop a dependency or feature, or raise max-unique-crates under [gui] in arch/budget.toml in a reviewed diff"
            ),
            Self::GuiProcMacro { name } => write!(
                f,
                "GUI proc-macro crate {name} is not allowed: add it to proc-macro-allow under [gui] in arch/budget.toml in a reviewed diff, saying what it costs"
            ),
        }
    }
}

/// Breaches and things worth a look.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Verdict {
    /// Each one fails a blocking run.
    pub(crate) violations: Vec<Violation>,
    /// Never fail a run.
    pub(crate) notes: Vec<String>,
}

impl Violation {
    /// Whether this breach fails a run: a time breach follows `time-mode`, every count and
    /// proc-macro breach follows `mode`; `enforce` blocks them all.
    const fn blocks(&self, budget: &Budget, enforce: bool) -> bool {
        let mode = match self {
            Self::CheckTooSlow { .. } => budget.time_mode,
            Self::TooManyCrates { .. }
            | Self::ProcMacro { .. }
            | Self::GuiTooManyCrates { .. }
            | Self::GuiProcMacro { .. } => budget.mode,
        };
        enforce || matches!(mode, Mode::Block)
    }
}

impl Verdict {
    /// Whether any breach fails the run.
    pub(crate) fn fails(&self, budget: &Budget, enforce: bool) -> bool {
        self.violations
            .iter()
            .any(|violation| violation.blocks(budget, enforce))
    }
}

/// The time limit: the cap plus its tolerance.
pub(crate) const fn time_limit(budget: &Budget) -> Duration {
    let millis = budget
        .max_check_seconds
        .saturating_mul(1000)
        .saturating_mul(100_u64.saturating_add(budget.tolerance_percent))
        / 100;
    Duration::from_millis(millis)
}

fn evaluate_gui(budget: &Budget, graph: &Graph, verdict: &mut Verdict) {
    let gui = &budget.gui;
    if graph.unique_crates > gui.max_unique_crates {
        verdict.violations.push(Violation::GuiTooManyCrates {
            measured: graph.unique_crates,
            max: gui.max_unique_crates,
        });
    }
    verdict.violations.extend(
        graph
            .proc_macros
            .difference(&gui.proc_macro_allow)
            .map(|name| Violation::GuiProcMacro { name: name.clone() }),
    );
    verdict.notes.extend(
        gui.proc_macro_allow
            .difference(&graph.proc_macros)
            .map(|name| {
                format!(
                    "{name} is allowed under [gui] but no longer in its graph: remove it from proc-macro-allow"
                )
            }),
    );
}

/// Compare one measurement with the budget.
pub(crate) fn evaluate(budget: &Budget, measured: &Measured) -> Verdict {
    let mut verdict = Verdict::default();
    if measured.unique_crates > budget.max_unique_crates {
        verdict.violations.push(Violation::TooManyCrates {
            measured: measured.unique_crates,
            max: budget.max_unique_crates,
        });
    }
    verdict.violations.extend(
        measured
            .proc_macros
            .difference(&budget.proc_macro_allow)
            .map(|name| Violation::ProcMacro { name: name.clone() }),
    );
    verdict.notes.extend(
        budget
            .proc_macro_allow
            .difference(&measured.proc_macros)
            .map(|name| {
                format!(
                    "{name} is allowed but no longer in the graph: remove it from proc-macro-allow"
                )
            }),
    );
    if let Some(graph) = &measured.gui {
        evaluate_gui(budget, graph, &mut verdict);
    }
    if let Some(times) = &measured.check {
        let limit = time_limit(budget);
        if let Some(median) = times.median()
            && median > limit
        {
            verdict
                .violations
                .push(Violation::CheckTooSlow { median, limit });
        }
        if times.0.len() > 1
            && times.spread().saturating_mul(2) > Duration::from_secs(budget.max_check_seconds)
        {
            verdict.notes.push(format!(
                "runs differ by {:.1}s: the time reading is noisy, trust the crate counts",
                times.spread().as_secs_f64()
            ));
        }
    }
    verdict
}

/// The report `budget` prints.
pub(crate) fn render(budget: &Budget, measured: &Measured, verdict: &Verdict) -> String {
    let word = |mode: Mode| match mode {
        Mode::Report => "report-only",
        Mode::Block => "blocking",
    };
    let mode = format!(
        "counts {}, time {}",
        word(budget.mode),
        word(budget.time_mode)
    );
    let check = match measured
        .check
        .as_ref()
        .and_then(|times| times.median().map(|median| (times, median)))
    {
        Some((times, median)) => format!(
            "  clean check    {:>5.1}s  limit {:.1}s  ({} runs, spread {:.1}s)",
            median.as_secs_f64(),
            time_limit(budget).as_secs_f64(),
            times.0.len(),
            times.spread().as_secs_f64()
        ),
        None => "  clean check    skipped".to_owned(),
    };
    let macros = measured
        .proc_macros
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join(", ");
    let gui = measured.gui.as_ref().map(|graph| {
        format!(
            "  gui crates     {:>4}  cap {}  proc-macros {} allowed {}",
            graph.unique_crates,
            budget.gui.max_unique_crates,
            graph.proc_macros.len(),
            budget.gui.proc_macro_allow.len()
        )
    });
    let mut lines = vec![
        format!("budget ({mode})"),
        format!(
            "  unique crates  {:>4}  cap {}",
            measured.unique_crates, budget.max_unique_crates
        ),
        format!(
            "  proc-macros    {:>4}  allowed {}: {macros}",
            measured.proc_macros.len(),
            budget.proc_macro_allow.len()
        ),
        check,
    ];
    lines.extend(gui);
    lines.extend(
        verdict
            .violations
            .iter()
            .map(|violation| format!("FAIL {violation}")),
    );
    lines.extend(verdict.notes.iter().map(|note| format!("note {note}")));
    if verdict.violations.is_empty() {
        lines.push("within budget".to_owned());
    }
    lines.push(String::new());
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;
    use crate::budget::model::{CheckTimes, GuiBudget};
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    fn set(names: &[&str]) -> BTreeSet<String> {
        names.iter().map(|name| (*name).to_owned()).collect()
    }

    fn budget() -> Budget {
        Budget {
            mode: Mode::Block,
            time_mode: Mode::Block,
            max_unique_crates: 100,
            max_check_seconds: 60,
            tolerance_percent: 50,
            proc_macro_allow: set(&["serde_derive", "thiserror-impl"]),
            gui: GuiBudget {
                crates: set(&["ob-gui"]),
                max_unique_crates: 300,
                proc_macro_allow: set(&["gpui_macros"]),
            },
        }
    }

    fn with_gui(mut seen: Measured, crates: usize, macros: &[&str]) -> Measured {
        seen.gui = Some(Graph {
            unique_crates: crates,
            proc_macros: set(macros),
        });
        seen
    }

    fn measured(crates: usize, macros: &[&str], secs: Option<&[u64]>) -> Measured {
        Measured {
            unique_crates: crates,
            proc_macros: set(macros),
            check: secs.map(|runs| {
                CheckTimes(
                    runs.iter()
                        .map(|seconds| Duration::from_secs(*seconds))
                        .collect(),
                )
            }),
            gui: None,
        }
    }

    #[rstest]
    #[case::at_the_baseline(measured(100, &["serde_derive"], Some(&[60])), vec![])]
    #[case::heavy_dependency(
        measured(101, &["serde_derive"], None),
        vec![Violation::TooManyCrates { measured: 101, max: 100 }]
    )]
    #[case::new_proc_macro(
        measured(90, &["serde_derive", "strum_macros"], None),
        vec![Violation::ProcMacro { name: "strum_macros".to_owned() }]
    )]
    #[case::slow_inside_tolerance(measured(90, &[], Some(&[90])), vec![])]
    #[case::slow_past_tolerance(
        measured(90, &[], Some(&[91])),
        vec![Violation::CheckTooSlow { median: Duration::from_secs(91), limit: Duration::from_secs(90) }]
    )]
    #[case::one_slow_run_does_not_move_the_median(measured(90, &[], Some(&[50, 51, 200])), vec![])]
    fn violations(#[case] seen: Measured, #[case] want: Vec<Violation>) {
        assert_eq!(evaluate(&budget(), &seen).violations, want);
    }

    #[rstest]
    #[case::inside_its_own_cap(with_gui(measured(90, &["serde_derive", "thiserror-impl"], None), 300, &["gpui_macros"]), vec![])]
    #[case::over_its_cap(
        with_gui(measured(90, &["serde_derive", "thiserror-impl"], None), 301, &["gpui_macros"]),
        vec![Violation::GuiTooManyCrates { measured: 301, max: 300 }]
    )]
    #[case::core_proc_macro_is_not_gui_allowed(
        with_gui(measured(90, &["serde_derive", "thiserror-impl"], None), 10, &["serde_derive"]),
        vec![Violation::GuiProcMacro { name: "serde_derive".to_owned() }]
    )]
    fn gui_graph_is_judged_by_its_own_numbers(
        #[case] seen: Measured,
        #[case] want: Vec<Violation>,
    ) {
        assert_eq!(evaluate(&budget(), &seen).violations, want);
    }

    #[rstest]
    #[case::count_breach_blocks(Mode::Block, Mode::Report, measured(101, &[], None), true)]
    #[case::slow_check_is_report_only(Mode::Block, Mode::Report, measured(90, &[], Some(&[200])), false)]
    #[case::slow_check_blocks_when_asked(Mode::Report, Mode::Block, measured(90, &[], Some(&[200])), true)]
    #[case::report_mode_counts_do_not_block(Mode::Report, Mode::Report, measured(101, &[], None), false)]
    fn time_and_counts_block_apart(
        #[case] mode: Mode,
        #[case] time_mode: Mode,
        #[case] seen: Measured,
        #[case] fails: bool,
    ) {
        let split = Budget {
            mode,
            time_mode,
            ..budget()
        };
        assert_eq!(evaluate(&split, &seen).fails(&split, false), fails);
    }

    #[test]
    fn enforce_blocks_a_report_only_time_breach() {
        let split = Budget {
            time_mode: Mode::Report,
            ..budget()
        };
        assert!(evaluate(&split, &measured(90, &[], Some(&[200]))).fails(&split, true));
    }

    #[test]
    fn stale_allow_entry_is_a_note_not_a_failure() {
        let verdict = evaluate(&budget(), &measured(90, &["serde_derive"], None));
        assert_eq!(verdict.violations, vec![]);
        assert_eq!(
            verdict.notes,
            vec![
                "thiserror-impl is allowed but no longer in the graph: remove it from proc-macro-allow"
            ]
        );
    }

    #[test]
    fn noisy_runs_are_flagged() {
        let seen = measured(90, &["serde_derive", "thiserror-impl"], Some(&[20, 60, 70]));
        let verdict = evaluate(&budget(), &seen);
        assert_eq!(
            verdict.notes,
            vec!["runs differ by 50.0s: the time reading is noisy, trust the crate counts"]
        );
        assert_eq!(verdict.violations, vec![]);
    }

    #[test]
    fn report_names_each_number_and_breach() {
        let seen = measured(101, &["serde_derive", "strum_macros"], Some(&[40]));
        let text = render(&budget(), &seen, &evaluate(&budget(), &seen));
        let want = "\
budget (counts blocking, time blocking)
  unique crates   101  cap 100
  proc-macros       2  allowed 2: serde_derive, strum_macros
  clean check     40.0s  limit 90.0s  (1 runs, spread 0.0s)
FAIL unique crates 101 is over the cap 100: drop a dependency, or raise max-unique-crates in arch/budget.toml in a reviewed diff
FAIL proc-macro crate strum_macros is not allowed: use a plain function or macro_rules!, or add it to proc-macro-allow in arch/budget.toml in a reviewed diff
note thiserror-impl is allowed but no longer in the graph: remove it from proc-macro-allow
";
        assert_eq!(text, want);
    }
}
