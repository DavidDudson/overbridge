//! `cargo xtask <task>`: repo dev tasks that are plain Rust instead of shell.

mod budget;
mod release;
mod skill_eval;
mod version;
mod version_run;

use std::io::{self, Read as _, Write};
use std::path::PathBuf;
use std::process::ExitCode;

const USAGE: &str = "usage: cargo xtask arch [--report] | cargo xtask budget [--runs N] [--skip-time] [--enforce] | cargo xtask release-next <auto|any> <last-tag> <YYYYMMDD> < git-log | cargo xtask version-check [--root <dir>] [<binary>...] | cargo xtask version-set <X.Y.Z[-pre]> [--root <dir>] | cargo xtask skill-eval <plugin>/<skill> [--base <ref>]";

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

/// Prints nothing when no commit releases.
fn release_next(
    rest: &[String],
    out: &mut impl Write,
    err: &mut impl Write,
) -> io::Result<ExitCode> {
    let [mode, last_tag, date] = rest else {
        writeln!(err, "{USAGE}")?;
        return Ok(ExitCode::from(2));
    };
    let mut log = String::new();

    io::stdin().read_to_string(&mut log)?;

    match release::next_version(mode, last_tag, date, &log) {
        Ok(Some(version)) => writeln!(out, "{version}")?,
        Ok(None) => {}
        Err(failure) => {
            writeln!(err, "xtask: {failure}")?;
            return Ok(ExitCode::from(2));
        }
    }

    Ok(ExitCode::SUCCESS)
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
        Some((task, rest)) if task == "release-next" => release_next(rest, &mut out, &mut err),
        Some((task, rest)) if task == "version-check" => {
            version_run::check(rest, &root(), &mut out)
        }
        Some((task, rest)) if task == "skill-eval" => {
            skill_eval::command(rest, &root(), &mut out, &mut err)
        }
        Some((task, rest)) if task == "version-set" => version_run::set(rest, &root(), &mut out),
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
