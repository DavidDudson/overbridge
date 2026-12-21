//! `cargo xtask <task>`: repo dev tasks that are plain Rust instead of shell.
//! `arch` prints every architecture violation as `path:line rule-id message`; `budget` is the compile-time gate.

mod budget;
mod release;
mod version;
mod version_run;

use std::io::{self, Read as _, Write};
use std::path::PathBuf;
use std::process::ExitCode;

const USAGE: &str = "usage: cargo xtask arch [--report] | cargo xtask budget [--runs N] [--skip-time] [--enforce] | cargo xtask release-next <last-tag> [<manifest-version>] < git-log | cargo xtask version-get | cargo xtask version-check [--root <dir>] [<binary>...] | cargo xtask version-set <X.Y.Z> [--root <dir>]";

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

/// Print the next version for the commit log on stdin, or nothing when no commit releases.
fn release_next(
    rest: &[String],
    out: &mut impl Write,
    err: &mut impl Write,
) -> io::Result<ExitCode> {
    let (last_tag, manifest) = match rest {
        [last_tag] => (last_tag, None),
        [last_tag, manifest] => (last_tag, Some(manifest.as_str())),
        _ => {
            writeln!(err, "{USAGE}")?;
            return Ok(ExitCode::from(2));
        }
    };
    let mut log = String::new();

    io::stdin().read_to_string(&mut log)?;

    match release::next_version(last_tag, &log, manifest) {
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
        Some((task, _)) if task == "version-get" => version_run::get(&root(), &mut out),
        Some((task, rest)) if task == "version-check" => {
            version_run::check(rest, &root(), &mut out)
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
