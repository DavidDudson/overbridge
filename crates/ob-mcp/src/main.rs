//! `ob-mcp`: hands its stdio to `ob mcp`, the tool server that knows the providers.

use std::io::Write as _;
use std::os::unix::process::CommandExt as _;
use std::process::{Command, ExitCode};

fn main() -> ExitCode {
    let err = Command::new(ob_mcp::ob_program()).arg("mcp").exec();
    // stdout carries the protocol, so the reason goes to stderr
    let _reported = writeln!(std::io::stderr(), "ob-mcp: cannot run `ob mcp`: {err}");

    ExitCode::FAILURE
}
