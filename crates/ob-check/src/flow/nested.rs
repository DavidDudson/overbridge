//! A nested check: the command runs at once, with no ticket and no record.

use std::path::Path;
use std::process::Command;

use super::{Outcome, Plan, exit_code_of};

/// A nested check inside a held run: the command runs at once, with no ticket and no history.
pub(super) fn run_nested(plan: &Plan, stdout_file: Option<&Path>) -> Result<Outcome, NestedError> {
    let inv = &plan.inv;
    let (program, rest) = inv.cmd.split_first().ok_or(NestedError::Empty)?;
    let mut command = Command::new(program);
    command
        .args(rest)
        .current_dir(&inv.cwd)
        .envs(inv.env.iter().map(|(kind, val)| (kind, val)));
    if let Some(file) = stdout_file {
        command.stdout(std::fs::File::create(file).map_err(NestedError::Create)?);
    }
    let status = command.status().map_err(|source| NestedError::Spawn {
        program: program.clone(),
        source,
    })?;

    Ok(Outcome {
        code: exit_code_of(status),
        tail: String::new(),
        output: String::new(),
    })
}

/// Why a nested check's command did not run.
#[derive(Debug, thiserror::Error)]
pub(super) enum NestedError {
    #[error("empty command")]
    Empty,
    #[error("cannot write the output file: {0}")]
    Create(std::io::Error),
    #[error("{program}: {source}")]
    Spawn {
        program: String,
        source: std::io::Error,
    },
}
