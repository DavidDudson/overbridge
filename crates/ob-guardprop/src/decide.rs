//! `guard apply` and `guard reject`: the user's decisions, after reading the diff.

use std::fs;
use std::io::Write as _;
use std::os::unix::fs::{OpenOptionsExt as _, PermissionsExt as _};
use std::path::Path;

use crate::env::{Env, Reply, find};
use crate::failure::Failure;
use crate::patch::try_patch;
use crate::shown::shown_diff;
use crate::store::{Proposal, Status, random_id, read, read_config, write};
use crate::view::describe;

/// The exit code for a call an agent may not make.
const REFUSED: i32 = 77;

/// `now_ms` as the number a stored proposal keeps.
fn stamp(now_ms: i64) -> f64 {
    now_ms.to_string().parse().unwrap_or_default()
}

fn short(id: &str) -> &str {
    id.get(..8).unwrap_or(id)
}

/// Whether the user said yes to `question`, shown after the proposal.
fn confirmed(env: &Env<'_>, found: &Proposal, diff: Option<&str>, ending: &str) -> bool {
    let mut lines = describe(found, diff, env.now_ms);

    lines.push(String::new());
    lines.push(ending.to_owned());

    (env.confirm)(&lines.join("\n"))
}

/// Write `text` to `target` by a temporary file beside it, so a reader never sees half of it.
fn replace_file(target: &Path, text: &str) -> Result<(), Failure> {
    let failed = |err: std::io::Error| Failure::new(err.to_string());
    let tmp = target.with_file_name(format!(
        "{}.{}.tmp",
        target
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default(),
        random_id()
    ));
    let saved = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&tmp)
        .and_then(|mut file| file.write_all(text.as_bytes()))
        .and_then(|()| fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600)))
        .and_then(|()| fs::rename(&tmp, target));

    if saved.is_err() {
        // the temporary file may not exist; nothing more can be done about it
        fs::remove_file(&tmp).unwrap_or_default();
    }

    saved.map_err(failed)
}

fn reject(env: &Env<'_>, found: &Proposal) -> Result<Reply, Failure> {
    let shown = shown_diff(env, found)?;

    if !confirmed(env, found, shown.as_deref(), "Reject this proposal? [y/N] ") {
        return Ok(Reply::said(1, "not confirmed: nothing changed"));
    }
    write(
        env.meta,
        &Proposal {
            status: Status::Rejected,
            decided_at: Some(stamp(env.now_ms)),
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
    let applied = match try_patch(&before, patch) {
        Ok(applied) => applied,
        Err(reason) => {
            return Ok(Reply::said(
                1,
                &format!("overbridge guard apply: {}", reason.0),
            ));
        }
    };

    if applied.diff.trim().is_empty() {
        return Ok(Reply::said(
            1,
            "overbridge guard apply: there is no diff to show, so nothing was changed",
        ));
    }
    if !confirmed(
        env,
        found,
        Some(&applied.diff),
        "Write this change to the root config.yml? [y/N] ",
    ) {
        return Ok(Reply::said(1, "not confirmed: nothing changed"));
    }
    // the file must still be what the diff was drawn against
    if read_config(env.config_file)? != before {
        return Ok(Reply::said(
            1,
            "overbridge guard apply: the root config.yml changed while you were reading: run apply again",
        ));
    }
    let backup = env
        .meta
        .join("proposals")
        .join(format!("{}.before.yml", found.id));

    replace_file(&backup, &before)?;
    let target = fs::canonicalize(env.config_file).map_err(|err| Failure::new(err.to_string()))?;

    replace_file(&target, &applied.text)?;
    write(
        env.meta,
        &Proposal {
            status: Status::Applied,
            decided_at: Some(stamp(env.now_ms)),
            ..read(env.meta, &found.id).unwrap_or_else(|| found.clone())
        },
    )?;

    Ok(Reply::said(
        0,
        &format!(
            "applied {}: the previous config.yml is in {}",
            short(&found.id),
            backup.display()
        ),
    ))
}

/// `guard apply <id>` or `guard reject <id>`.
pub(crate) fn decide(word: &str, env: &Env<'_>, rest: &[String]) -> Reply {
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
