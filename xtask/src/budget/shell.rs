//! The part that spawns cargo.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use super::model::{BudgetError, CheckTimes, Measured};
use super::parse::parse_tree;

/// The platform the tree is read for, so the numbers do not depend on the machine (or pull in wasm-only crates).
const TREE_TARGET: &str = "x86_64-unknown-linux-gnu";

/// What the gate needs from cargo; a fake in tests.
pub(crate) trait Cargo {
    /// `cargo tree --prefix none --format "{p}"` over the whole workspace for `TREE_TARGET`.
    fn tree(&self) -> Result<String, BudgetError>;
    /// Wall time of one `cargo check` into an empty target directory.
    fn clean_check(&self) -> Result<Duration, BudgetError>;
}

/// Measure the workspace: always the tree, and `runs` clean checks when `time` is set.
pub(crate) fn measure(
    cargo: &impl Cargo,
    runs: usize,
    time: bool,
) -> Result<Measured, BudgetError> {
    let facts = parse_tree(&cargo.tree()?);
    let check = if time {
        Some(CheckTimes(
            (0..runs)
                .map(|_| cargo.clean_check())
                .collect::<Result<Vec<_>, _>>()?,
        ))
    } else {
        None
    };
    Ok(Measured {
        unique_crates: facts.crates.len(),
        proc_macros: facts.proc_macros,
        check,
    })
}

/// Cargo run as a child process in the workspace root.
#[derive(Debug)]
pub(crate) struct SystemCargo {
    root: PathBuf,
}

impl SystemCargo {
    pub(crate) fn new(root: &Path) -> Self {
        Self {
            root: root.to_path_buf(),
        }
    }

    fn command(&self, args: &[&str]) -> Command {
        let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
        let mut command = Command::new(cargo);
        command.args(args).current_dir(&self.root);
        command
    }
}

fn failure(args: &[&str], detail: String) -> BudgetError {
    BudgetError::Cargo {
        command: format!("cargo {}", args.join(" ")),
        detail,
    }
}

impl Cargo for SystemCargo {
    fn tree(&self) -> Result<String, BudgetError> {
        let args = [
            "tree",
            "--workspace",
            "--locked",
            "--target",
            TREE_TARGET,
            "--prefix",
            "none",
            "--format",
            "{p}",
        ];
        let output = self
            .command(&args)
            .output()
            .map_err(|err| failure(&args, err.to_string()))?;
        if !output.status.success() {
            return Err(failure(
                &args,
                String::from_utf8_lossy(&output.stderr).trim().to_owned(),
            ));
        }
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    }

    fn clean_check(&self) -> Result<Duration, BudgetError> {
        let args = [
            "check",
            "--workspace",
            "--all-targets",
            "--locked",
            "--quiet",
        ];
        let target = self.root.join("target").join("xtask-budget");
        let cleared = |source| BudgetError::Io {
            path: target.display().to_string(),
            source,
        };
        match std::fs::remove_dir_all(&target) {
            Ok(()) => {}
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => return Err(cleared(err)),
        }
        let started = Instant::now();
        let status = self
            .command(&args)
            .env("CARGO_TARGET_DIR", &target)
            .status()
            .map_err(|err| failure(&args, err.to_string()))?;
        let elapsed = started.elapsed();
        std::fs::remove_dir_all(&target).map_err(cleared)?;
        if status.success() {
            Ok(elapsed)
        } else {
            Err(failure(&args, format!("exit {status}")))
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;
    use pretty_assertions::assert_eq;

    struct Fake {
        tree: &'static str,
        checks: Cell<u64>,
    }

    impl Cargo for Fake {
        fn tree(&self) -> Result<String, BudgetError> {
            Ok(self.tree.to_owned())
        }

        fn clean_check(&self) -> Result<Duration, BudgetError> {
            self.checks.set(self.checks.get().saturating_add(1));
            Ok(Duration::from_secs(self.checks.get().saturating_mul(10)))
        }
    }

    const TREE: &str =
        "ob v0.0.0 (/repo/crates/ob)\nserde v1.0.1\nserde_derive v1.0.1 (proc-macro)\n";

    #[test]
    fn times_each_run_and_reads_the_tree() {
        let fake = Fake {
            tree: TREE,
            checks: Cell::new(0),
        };
        let got = measure(&fake, 3, true).ok();
        let secs: Option<Vec<u64>> = got
            .as_ref()
            .and_then(|entry| entry.check.as_ref())
            .map(|times| times.0.iter().map(Duration::as_secs).collect());
        assert_eq!(secs, Some(vec![10, 20, 30]));
        assert_eq!(
            got.map(|entry| (entry.unique_crates, entry.proc_macros.len())),
            Some((2, 1))
        );
    }

    #[test]
    fn skipping_time_runs_no_check() {
        let fake = Fake {
            tree: TREE,
            checks: Cell::new(0),
        };
        let got = measure(&fake, 3, false).ok();
        assert_eq!(got.map(|entry| entry.check), Some(None));
        assert_eq!(fake.checks.get(), 0);
    }
}
