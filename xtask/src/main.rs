//! `cargo xtask <task>`: repo dev tasks that are plain Rust instead of shell.
//! `arch` prints every architecture violation as `path:line rule-id message`; `budget` is the compile-time gate.

mod budget;

use std::io::{self, Write};
use std::path::PathBuf;
use std::process::ExitCode;

const USAGE: &str =
    "usage: cargo xtask arch [--report] | cargo xtask budget [--runs N] [--skip-time] [--enforce]";

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .map_or_else(|| PathBuf::from("."), PathBuf::from)
}

fn arch_report(out: &mut impl Write, err: &mut impl Write) -> io::Result<ExitCode> {
    match xtask::report(&root()) {
        Ok(lines) => {
            for line in &lines {
                writeln!(out, "{line}")?;
            }
            Ok(ExitCode::SUCCESS)
        }
        Err(error) => {
            writeln!(err, "arch: {error}")?;
            Ok(ExitCode::from(2))
        }
    }
}

fn arch(out: &mut impl Write, err: &mut impl Write) -> io::Result<ExitCode> {
    match xtask::run_arch(&root()) {
        Ok(found) if found.is_empty() => {
            writeln!(out, "arch: ok")?;
            Ok(ExitCode::SUCCESS)
        }
        Ok(found) => {
            for violation in &found {
                writeln!(out, "{violation}")?;
            }
            writeln!(out, "arch: {} violation(s)", found.len())?;
            Ok(ExitCode::FAILURE)
        }
        Err(error) => {
            writeln!(err, "arch: {error}")?;
            Ok(ExitCode::from(2))
        }
    }
}

fn run() -> io::Result<ExitCode> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut out = io::stdout().lock();
    let mut err = io::stderr().lock();
    match args.split_first() {
        Some((task, rest))
            if task == "arch" && rest.first().is_some_and(|arg| arg == "--report") =>
        {
            arch_report(&mut out, &mut err)
        }
        Some((task, rest)) if task == "arch" && rest.is_empty() => arch(&mut out, &mut err),
        Some((task, rest)) if task == "budget" => match budget::run(rest, &mut out) {
            Ok(code) => Ok(code),
            Err(failure) => {
                writeln!(err, "xtask: {failure}")?;
                Ok(ExitCode::from(2))
            }
        },
        _ => {
            writeln!(err, "{USAGE}")?;
            Ok(ExitCode::from(2))
        }
    }
}

fn main() -> ExitCode {
    run().unwrap_or_else(|_| ExitCode::from(2))
}
