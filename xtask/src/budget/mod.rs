//! `cargo xtask budget`: the compile-time and dependency budget gate.
//!
//! Three numbers are compared with `arch/budget.toml`: the median wall time of a clean
//! `cargo check`, the count of unique crates in `cargo tree`, and the proc-macro crates in it.
//! `model` holds the data, `parse` reads `cargo tree`, `eval` is the pure comparison and
//! `shell` is the only part that spawns cargo.

mod eval;
mod model;
mod parse;
mod shell;

use std::io::Write;
use std::path::Path;
use std::process::ExitCode;
use std::str::FromStr as _;

pub(crate) use model::BudgetError;
use model::{Budget, Mode};

const BUDGET_FILE: &str = "arch/budget.toml";

/// Command-line options of `budget`.
#[derive(Debug, PartialEq, Eq)]
struct Options {
    runs: usize,
    time: bool,
    enforce: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            runs: 1,
            time: true,
            enforce: false,
        }
    }
}

impl Options {
    fn parse(args: &[String]) -> Result<Self, BudgetError> {
        let mut options = Self::default();
        let mut rest = args.iter();
        while let Some(arg) = rest.next() {
            match arg.as_str() {
                "--skip-time" => options.time = false,
                "--enforce" => options.enforce = true,
                "--runs" => {
                    let value = rest
                        .next()
                        .ok_or_else(|| BudgetError::Usage("--runs needs a number".to_owned()))?;
                    options.runs = value
                        .parse::<usize>()
                        .ok()
                        .filter(|runs| *runs > 0)
                        .ok_or_else(|| {
                            BudgetError::Usage(format!("--runs {value}: want a positive number"))
                        })?;
                }
                other => return Err(BudgetError::Usage(format!("unknown option {other}"))),
            }
        }
        Ok(options)
    }
}

/// Run the gate from the workspace root and print the report. Exit 1 only when the budget is
/// broken and the mode is `block` (or `--enforce` was given).
pub(crate) fn run(args: &[String], out: &mut impl Write) -> Result<ExitCode, BudgetError> {
    let options = Options::parse(args)?;
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let budget_path = root.join(BUDGET_FILE);
    let text = std::fs::read_to_string(&budget_path).map_err(|source| BudgetError::Io {
        path: BUDGET_FILE.to_owned(),
        source,
    })?;
    let budget = Budget::from_str(&text)?;
    let cargo = shell::SystemCargo::new(&root);
    let measured = shell::measure(&cargo, options.runs, options.time)?;
    let verdict = eval::evaluate(&budget, &measured);
    out.write_all(eval::render(&budget, &measured, &verdict).as_bytes())
        .map_err(|source| BudgetError::Io {
            path: "stdout".to_owned(),
            source,
        })?;
    let blocking = options.enforce || budget.mode == Mode::Block;
    Ok(if verdict.violations.is_empty() || !blocking {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use rstest::rstest;

    fn words(line: &str) -> Vec<String> {
        line.split_whitespace().map(str::to_owned).collect()
    }

    #[rstest]
    #[case("", Options { runs: 1, time: true, enforce: false })]
    #[case("--runs 3", Options { runs: 3, time: true, enforce: false })]
    #[case("--skip-time --enforce", Options { runs: 1, time: false, enforce: true })]
    fn options_parse(#[case] line: &str, #[case] want: Options) {
        assert_eq!(Options::parse(&words(line)).ok(), Some(want), "{line}");
    }

    #[rstest]
    #[case("--runs")]
    #[case("--runs 0")]
    #[case("--runs many")]
    #[case("--bogus")]
    fn options_reject(#[case] line: &str) {
        assert!(Options::parse(&words(line)).is_err(), "{line}");
    }
}
