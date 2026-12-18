//! `guard apply` and `guard reject`: the user's half of a proposal. Only the user decides, from a terminal outside an agent.

use std::fs;
use std::io::Write as _;
use std::os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _, PermissionsExt as _};
use std::path::Path;

use ob_fs::f64_from_i64;

use crate::env::{Env, Reply, find};
use crate::failure::Failure;
use crate::patch::try_patch;
use crate::store::{Proposal, Status, read, read_config, write};
use crate::view::describe;

/// The exit code for a call an agent or an admin workspace may not make.
const REFUSED: i32 = 77;

/// The first eight characters of an id.
fn short(id: &str) -> &str {
    id.get(..8).unwrap_or(id)
}

/// Write `text` to `file` readable by the owner alone, replacing what is there.
fn put(file: &Path, text: &str) -> Result<(), Failure> {
    let failed = |err: std::io::Error| Failure::new(err.to_string());
    let mut out = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(file)
        .map_err(failed)?;

    out.write_all(text.as_bytes()).map_err(failed)?;
    fs::set_permissions(file, fs::Permissions::from_mode(0o600)).map_err(failed)
}

/// Replace the root config with `text`, through a scratch file beside it so a reader never sees half of it.
fn replace_config(config_file: &Path, text: &str) -> Result<(), Failure> {
    let failed = |err: std::io::Error| Failure::new(err.to_string());
    let target = fs::canonicalize(config_file).map_err(failed)?;
    let scratch = target.with_file_name(format!(
        "{}.{}.tmp",
        target
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default(),
        std::process::id()
    ));
    let saved = put(&scratch, text).and_then(|()| fs::rename(&scratch, &target).map_err(failed));

    // a scratch file that was renamed is already gone
    fs::remove_file(&scratch).unwrap_or_default();

    saved
}

/// The diff the stored patch makes now, or the reason it no longer does.
fn shown(env: &Env<'_>, found: &Proposal) -> Result<Option<String>, Failure> {
    let Some(patch) = found.patch.as_deref() else {
        return Ok(None);
    };
    let current = read_config(env.config_file)?;

    Ok(Some(match try_patch(&current, patch) {
        Ok(applied) => applied.diff,
        Err(reason) => format!("(this patch no longer applies: {})", reason.0),
    }))
}

fn reject(env: &Env<'_>, found: &Proposal) -> Result<Reply, Failure> {
    let question = describe(found, shown(env, found)?.as_deref(), env.now_ms)
        .into_iter()
        .chain([String::new(), "Reject this proposal? [y/N] ".to_owned()])
        .collect::<Vec<_>>()
        .join("\n");

    if !(env.confirm)(&question) {
        return Ok(Reply::said(1, "not confirmed: nothing changed"));
    }
    write(
        env.meta,
        &Proposal {
            status: Status::Rejected,
            decided_at: Some(f64_from_i64(env.now_ms)),
            ..found.clone()
        },
    )?;

    Ok(Reply::said(0, &format!("rejected {}", short(&found.id))))
}

fn apply(env: &Env<'_>, found: &Proposal) -> Result<Reply, Failure> {
    let Some(patch) = found.patch.as_deref() else {
        return Ok(Reply::said(
            1,
            "that proposal has no patch yet: an admin workspace drafts it with `overbridge guard draft`",
        ));
    };
    let before = read_config(env.config_file)?;
    let made = match try_patch(&before, patch) {
        Ok(made) => made,
        Err(reason) => {
            return Ok(Reply::said(
                1,
                &format!("overbridge guard apply: {}", reason.0),
            ));
        }
    };

    if made.diff.trim().is_empty() {
        return Ok(Reply::said(
            1,
            "overbridge guard apply: there is no diff to show, so nothing was changed",
        ));
    }
    let question = describe(found, Some(&made.diff), env.now_ms)
        .into_iter()
        .chain([
            String::new(),
            "Write this change to the root config.yml? [y/N] ".to_owned(),
        ])
        .collect::<Vec<_>>()
        .join("\n");

    if !(env.confirm)(&question) {
        return Ok(Reply::said(1, "not confirmed: nothing changed"));
    }
    // the file must still be what the diff was drawn against
    if read_config(env.config_file)? != before {
        return Ok(Reply::said(
            1,
            "overbridge guard apply: the root config.yml changed while you were reading: run apply again",
        ));
    }
    let proposals = env.meta.join("proposals");
    let kept = proposals.join(format!("{}.before.yml", found.id));

    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&proposals)
        .map_err(|err| Failure::new(err.to_string()))?;
    put(&kept, &before)?;
    replace_config(env.config_file, &made.text)?;
    let latest = read(env.meta, &found.id).unwrap_or_else(|| found.clone());

    write(
        env.meta,
        &Proposal {
            status: Status::Applied,
            decided_at: Some(f64_from_i64(env.now_ms)),
            ..latest
        },
    )?;

    Ok(Reply::said(
        0,
        &format!(
            "applied {}: the previous config.yml is in {}",
            short(&found.id),
            kept.display()
        ),
    ))
}

/// `guard apply <id>` or `guard reject <id>`.
pub(crate) fn decide(env: &Env<'_>, word: &str, rest: &[String]) -> Reply {
    if env.under_agent || env.admin {
        return Reply::said(
            REFUSED,
            &format!(
                "overbridge guard {word}: applying and rejecting rule changes is the user's: run it from a terminal outside Claude, in no admin workspace"
            ),
        );
    }
    let found = match find(env, rest.first().map(String::as_str)) {
        Ok(found) => found,
        Err(failure) => return Reply::said(1, &failure.0),
    };

    if !found.status.is_open() {
        return Reply::said(
            1,
            &format!(
                "proposal {} is already {}",
                short(&found.id),
                found.status.word()
            ),
        );
    }
    if !env.interactive {
        return Reply::said(
            1,
            &format!("overbridge guard {word}: it needs a terminal to confirm"),
        );
    }
    let done = if word == "reject" {
        reject(env, &found)
    } else {
        apply(env, &found)
    };

    done.unwrap_or_else(|failure| Reply::thrown(&failure.0))
}
