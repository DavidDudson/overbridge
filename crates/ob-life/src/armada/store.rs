//! `<meta>/armada/<name>.json`, one file an armada, changed only under its lock.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use ob_armada::Armada;
use ob_fs::{FsError, LockError, LockPolicy, SystemPace, UpdateError, update_json};

use crate::Ctx;
use crate::failure::Failure;
use crate::new::valid_name;

const DIR: &str = "armada";

pub(crate) fn dir(ctx: &Ctx<'_>) -> PathBuf {
    ctx.env.meta().join(DIR)
}

fn path(ctx: &Ctx<'_>, name: &str) -> Result<PathBuf, Failure> {
    if !valid_name(name) {
        return Err(Failure::say(format!("invalid armada name '{name}'")));
    }

    Ok(dir(ctx).join(format!("{name}.json")))
}

fn unread(name: &str, file: &Path, fault: &std::io::Error) -> Failure {
    if fault.kind() == ErrorKind::NotFound {
        Failure::say(format!("no armada '{name}'"))
    } else {
        Failure::say(format!("{}: {fault}", file.display()))
    }
}

pub(crate) fn read(ctx: &Ctx<'_>, name: &str) -> Result<Armada, Failure> {
    let file = path(ctx, name)?;
    let text = std::fs::read_to_string(&file).map_err(|fault| unread(name, &file, &fault))?;

    serde_json::from_str(&text)
        .map_err(|fault| Failure::say(format!("{}: {fault}", file.display())))
}

/// Every armada, in name order.
pub(crate) fn all(ctx: &Ctx<'_>) -> Result<Vec<Armada>, Failure> {
    let entries = match std::fs::read_dir(dir(ctx)) {
        Ok(entries) => entries,
        Err(fault) if fault.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(fault) => return Err(Failure::say(format!("{}: {fault}", dir(ctx).display()))),
    };
    let mut names: Vec<String> = entries
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let file = entry.file_name().into_string().ok()?;

            file.strip_suffix(".json").map(str::to_owned)
        })
        .collect();

    names.sort();
    names.iter().map(|name| read(ctx, name)).collect()
}

fn update<Out>(
    ctx: &Ctx<'_>,
    name: &str,
    change: impl FnOnce(&mut Armada) -> Result<Out, Failure>,
) -> Result<Out, Failure> {
    let file = path(ctx, name)?;
    let lock = dir(ctx).join(format!("{name}.lock"));
    let done = update_json(
        &file,
        (&lock, LockPolicy::default()),
        &SystemPace,
        Armada::default,
        change,
    );

    match done {
        Ok(out) => Ok(out),
        Err(UpdateError::Aborted(failure)) => Err(failure),
        Err(UpdateError::Fs(FsError::Lock(held @ LockError::Held { .. }))) => {
            Err(Failure::say(held.to_string()))
        }
        Err(UpdateError::Fs(fault)) => Err(Failure::say(format!("{}: {fault}", file.display()))),
    }
}

/// Save a new armada; a finished one of the same name is replaced.
pub(crate) fn create(ctx: &Ctx<'_>, armada: &Armada) -> Result<(), Failure> {
    update(ctx, &armada.name, |held| {
        if !held.name.is_empty() && !held.done() {
            return Err(Failure::say(format!(
                "armada {} exists. Remove it first with `overbridge armada rm {}`",
                held.name, held.name
            )));
        }
        *held = armada.clone();

        Ok(())
    })
}

/// Make or change the armada `name` under its lock.
pub(crate) fn upsert<Out>(
    ctx: &Ctx<'_>,
    name: &str,
    change: impl FnOnce(&mut Armada) -> Result<Out, Failure>,
) -> Result<Out, Failure> {
    update(ctx, name, change)
}

/// Change an armada that exists.
pub(crate) fn change<Out>(
    ctx: &Ctx<'_>,
    name: &str,
    change: impl FnOnce(&mut Armada) -> Result<Out, Failure>,
) -> Result<Out, Failure> {
    // checked first: a change would otherwise create the file
    read(ctx, name)?;
    update(ctx, name, change)
}

pub(crate) fn remove(ctx: &mut Ctx<'_>, name: &str) -> Result<(), Failure> {
    let file = path(ctx, name)?;

    std::fs::remove_file(&file).map_err(|fault| unread(name, &file, &fault))?;
    drop(writeln!(
        ctx.out,
        "removed armada {name}; its workspaces stay"
    ));

    Ok(())
}
