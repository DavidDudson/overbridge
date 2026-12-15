//! `cargo xtask <task>`: repo dev tasks that are plain Rust instead of shell.

mod budget;

use std::io::{self, Write};
use std::process::ExitCode;

const USAGE: &str = "usage: cargo xtask budget [--runs N] [--skip-time] [--enforce]";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut out = io::stdout().lock();
    let mut err = io::stderr().lock();
    let result = match args.split_first() {
        Some((task, rest)) if task == "budget" => budget::run(rest, &mut out),
        _ => Err(budget::Error::Usage(USAGE.to_owned())),
    };
    match result {
        Ok(code) => code,
        Err(e) => {
            if writeln!(err, "xtask: {e}").is_err() {
                return ExitCode::from(2);
            }
            ExitCode::from(2)
        }
    }
}
