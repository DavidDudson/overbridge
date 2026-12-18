//! The diff a stored patch makes against the config as it is now.

use crate::env::Env;
use crate::failure::Failure;
use crate::patch::try_patch;
use crate::store::{Proposal, read_config};

/// The diff the stored patch makes now, or the reason it no longer does; an unreadable config is the error.
pub(crate) fn shown_diff(env: &Env<'_>, found: &Proposal) -> Result<Option<String>, Failure> {
    let Some(patch) = found.patch.as_deref() else {
        return Ok(None);
    };
    let current = read_config(env.config_file)?;

    Ok(Some(match try_patch(&current, patch) {
        Ok(applied) => applied.diff,
        Err(reason) => format!("(this patch no longer applies: {})", reason.0),
    }))
}
