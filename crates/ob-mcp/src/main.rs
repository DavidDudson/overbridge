//! `ob-mcp`: the overbridge tool server on stdio; `ob mcp` runs the same code.

use std::io::Write as _;
use std::process::ExitCode;

fn main() -> ExitCode {
    match ob_mcp::run_child(ob_mcp::from_files, std::collections::BTreeSet::new) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            // stdout carries the protocol, so the reason goes to stderr
            let _reported = writeln!(std::io::stderr(), "ob-mcp: {err}");
            ExitCode::FAILURE
        }
    }
}
