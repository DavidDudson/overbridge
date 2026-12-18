//! The part that spawns cargo.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use super::model::{BudgetError, CheckTimes, Graph, Measured};
use super::parse::parse_tree;

/// The platform the tree is read for, so the numbers do not depend on the machine (or pull in wasm-only crates).
const TREE_TARGET: &str = "x86_64-unknown-linux-gnu";

/// Which workspace members one cargo call covers.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Scope<'a> {
    /// The whole workspace except the GUI crates.
    Core(&'a BTreeSet<String>),
    /// Only the GUI crates (and what they pull in).
    Gui(&'a BTreeSet<String>),
}

impl Scope<'_> {
    fn args(self) -> Vec<String> {
        match self {
            Self::Core(gui) => std::iter::once("--workspace".to_owned())
                .chain(
                    gui.iter()
                        .flat_map(|name| ["--exclude".to_owned(), name.clone()]),
                )
                .collect(),
            Self::Gui(gui) => gui
                .iter()
                .flat_map(|name| ["-p".to_owned(), name.clone()])
                .collect(),
        }
    }
}

/// What the gate needs from cargo; a fake in tests.
pub(crate) trait Cargo {
    /// `cargo tree --prefix none --format "{p}"` over `scope` for `TREE_TARGET`.
    fn tree(&self, scope: Scope<'_>) -> Result<String, BudgetError>;
    /// Wall time of one `cargo check` of `scope` into an empty target directory.
    fn clean_check(&self, scope: Scope<'_>) -> Result<Duration, BudgetError>;
}

/// Measure the workspace: always the core tree (and the GUI tree when `gui` lists crates), and `runs` clean
/// checks of the core when `time` is set.
pub(crate) fn measure(
    cargo: &impl Cargo,
    gui: &BTreeSet<String>,
    runs: usize,
    time: bool,
) -> Result<Measured, BudgetError> {
    let facts = parse_tree(&cargo.tree(Scope::Core(gui))?);
    let graph = if gui.is_empty() {
        None
    } else {
        let gui_facts = parse_tree(&cargo.tree(Scope::Gui(gui))?);
        Some(Graph {
            unique_crates: gui_facts.crates.len(),
            proc_macros: gui_facts.proc_macros,
        })
    };
    let check = if time {
        Some(CheckTimes(
            (0..runs)
                .map(|_| cargo.clean_check(Scope::Core(gui)))
                .collect::<Result<Vec<_>, _>>()?,
        ))
    } else {
        None
    };
    Ok(Measured {
        unique_crates: facts.crates.len(),
        proc_macros: facts.proc_macros,
        check,
        gui: graph,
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

    fn command(&self, args: &[String]) -> Command {
        let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
        let mut command = Command::new(cargo);
        command.args(args).current_dir(&self.root);
        command
    }
}

fn failure(args: &[String], detail: String) -> BudgetError {
    BudgetError::Cargo {
        command: format!("cargo {}", args.join(" ")),
        detail,
    }
}

impl Cargo for SystemCargo {
    fn tree(&self, scope: Scope<'_>) -> Result<String, BudgetError> {
        let mut args = vec!["tree".to_owned()];
        args.extend(scope.args());
        args.extend(
            [
                "--locked",
                "--target",
                TREE_TARGET,
                "--prefix",
                "none",
                "--format",
                "{p}",
            ]
            .map(str::to_owned),
        );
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

    fn clean_check(&self, scope: Scope<'_>) -> Result<Duration, BudgetError> {
        let mut args = vec!["check".to_owned()];
        args.extend(scope.args());
        args.extend(["--all-targets", "--locked", "--quiet"].map(str::to_owned));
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
        fn tree(&self, scope: Scope<'_>) -> Result<String, BudgetError> {
            Ok(match scope {
                Scope::Core(_) => self.tree,
                Scope::Gui(_) => GUI_TREE,
            }
            .to_owned())
        }

        fn clean_check(&self, _scope: Scope<'_>) -> Result<Duration, BudgetError> {
            self.checks.set(self.checks.get().saturating_add(1));
            Ok(Duration::from_secs(self.checks.get().saturating_mul(10)))
        }
    }

    const TREE: &str =
        "ob v0.0.0 (/repo/crates/ob)\nserde v1.0.1\nserde_derive v1.0.1 (proc-macro)\n";

    const GUI_TREE: &str = "ob-gui v0.0.0 (/repo/crates/ob-gui)\ngpui v0.3.0\nserde v1.0.1\nserde_derive v1.0.1 (proc-macro)\ngpui_macros v0.3.0 (proc-macro)\n";

    fn names(list: &[&str]) -> BTreeSet<String> {
        list.iter().map(|name| (*name).to_owned()).collect()
    }

    #[test]
    fn scopes_name_the_members_cargo_is_told_about() {
        let gui = names(&["ob-gui", "ob-gui-terminal"]);
        assert_eq!(
            Scope::Core(&gui).args(),
            [
                "--workspace",
                "--exclude",
                "ob-gui",
                "--exclude",
                "ob-gui-terminal"
            ]
        );
        assert_eq!(
            Scope::Gui(&gui).args(),
            ["-p", "ob-gui", "-p", "ob-gui-terminal"]
        );
        assert_eq!(Scope::Core(&BTreeSet::new()).args(), ["--workspace"]);
    }

    #[test]
    fn the_gui_graph_is_counted_apart_and_only_when_listed() {
        let fake = Fake {
            tree: TREE,
            checks: Cell::new(0),
        };
        let none = measure(&fake, &BTreeSet::new(), 1, false).ok();
        assert_eq!(none.map(|entry| entry.gui), Some(None));
        let listed = measure(&fake, &names(&["ob-gui"]), 1, false).ok();
        let graph = listed.and_then(|entry| entry.gui);
        assert_eq!(
            graph.map(|entry| (entry.unique_crates, entry.proc_macros.len())),
            Some((4, 2))
        );
    }

    #[test]
    fn times_each_run_and_reads_the_tree() {
        let fake = Fake {
            tree: TREE,
            checks: Cell::new(0),
        };
        let got = measure(&fake, &BTreeSet::new(), 3, true).ok();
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
        let got = measure(&fake, &BTreeSet::new(), 3, false).ok();
        assert_eq!(got.map(|entry| entry.check), Some(None));
        assert_eq!(fake.checks.get(), 0);
    }
}
