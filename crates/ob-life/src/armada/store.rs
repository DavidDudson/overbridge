//! `<meta>/armada/<name>.json`, one file an armada, changed only under its lock.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use ob_armada::Armada;
use ob_fs::{
    FsError, LockError, LockPolicy, StateLock, SystemPace, UpdateError, update_json, write_json,
};

use crate::Ctx;
use crate::failure::Failure;
use crate::new::valid_name;

const DIR: &str = "armada";
/// Under `DIR`: the records of closed armadas, which no live read scans.
const CLOSED: &str = "closed";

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

/// The armada `name`, else the last one closed under that name.
pub(crate) fn read_or_closed(ctx: &Ctx<'_>, name: &str) -> Result<Armada, Failure> {
    read(ctx, name).or_else(|unread| {
        closed(ctx)?
            .into_iter()
            .rev()
            .find(|armada| armada.name == name)
            .ok_or(unread)
    })
}

/// Every closed armada's record, the oldest first; one that does not read is left out.
pub(crate) fn closed(ctx: &Ctx<'_>) -> Result<Vec<Armada>, Failure> {
    let folder = dir(ctx).join(CLOSED);
    let entries = match std::fs::read_dir(&folder) {
        Ok(entries) => entries,
        Err(fault) if fault.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(fault) => return Err(Failure::say(format!("{}: {fault}", folder.display()))),
    };
    let mut found: Vec<Armada> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|file| file.extension().is_some_and(|ext| ext == "json"))
        .filter_map(|file| std::fs::read_to_string(file).ok())
        .filter_map(|text| serde_json::from_str(&text).ok())
        .collect();

    found.sort_by(|left, right| (left.closed_at, &left.name).cmp(&(right.closed_at, &right.name)));

    Ok(found)
}

/// Move the armada `name` to the closed records, unless a change since it was read reopened it.
/// `tell` runs under the armada's lock, so it speaks only of one that stays closed.
pub(crate) fn close(
    ctx: &Ctx<'_>,
    name: &str,
    tell: impl FnOnce(&Armada) -> Result<(), Failure>,
) -> Result<bool, Failure> {
    let file = path(ctx, name)?;
    let lock = dir(ctx).join(format!("{name}.lock"));
    let _held = StateLock::acquire(&lock, LockPolicy::default(), &SystemPace)
        .map_err(|fault| Failure::say(fault.to_string()))?;
    let armada = read(ctx, name)?;

    if !armada.closable() {
        return Ok(false);
    }
    tell(&armada)?;
    let record = keep_record(ctx, armada)?;

    if let Err(fault) = std::fs::remove_file(&file) {
        // a retry writes its own record
        drop(std::fs::remove_file(record));

        return Err(unread(name, &file, &fault));
    }

    Ok(true)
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
    names
        .iter()
        .filter_map(|name| match read(ctx, name) {
            // closed or removed since the folder was listed
            Err(_) if !dir(ctx).join(format!("{name}.json")).exists() => None,
            found => Some(found),
        })
        .collect()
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
        |armada| {
            // before, for the workspaces this change clears or forgets
            armada.keep_workspaces();
            let out = change(armada)?;
            armada.keep_workspaces();

            Ok(out)
        },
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

/// Write `armada` as closed now; the record's path.
fn keep_record(ctx: &Ctx<'_>, armada: Armada) -> Result<PathBuf, Failure> {
    let folder = dir(ctx).join(CLOSED);
    let record = folder.join(format!("{}.{}.json", armada.name, ctx.now_ms));
    let armada = Armada {
        closed_at: Some(ctx.now_ms),
        ..armada
    };

    std::fs::create_dir_all(&folder)
        .map_err(|fault| Failure::say(format!("{}: {fault}", folder.display())))?;
    write_json(&record, &armada).map_err(|fault| Failure::say(fault.to_string()))?;

    Ok(record)
}

/// Save a new armada; a finished one of the same name is replaced, its record kept.
pub(crate) fn create(ctx: &Ctx<'_>, armada: &Armada) -> Result<(), Failure> {
    update(ctx, &armada.name, |held| {
        if !held.name.is_empty() && !held.done() {
            return Err(Failure::say(format!(
                "armada {} exists. Remove it first with `overbridge armada rm {}`",
                held.name, held.name
            )));
        }
        // no pass closed it yet, so this is its last chance at a record
        if held.at_once.is_none() && !held.items.is_empty() {
            keep_record(ctx, held.clone())?;
        }
        *held = armada.clone();

        Ok(())
    })
}

/// Change the armada `closed` was the record of, reopening it when none is open under its name.
/// `change` refuses an armada it does not belong in.
pub(crate) fn reopen<Out>(
    ctx: &Ctx<'_>,
    closed: &Armada,
    change: impl FnOnce(&mut Armada) -> Result<Out, Failure>,
) -> Result<Out, Failure> {
    let mut reopened = false;
    let out = update(ctx, &closed.name, |held| {
        reopened = held.name.is_empty();
        if reopened {
            *held = Armada {
                closed_at: None,
                ..closed.clone()
            };
        }

        change(held)
    })?;

    if reopened && let Some(at) = closed.closed_at {
        let record = dir(ctx)
            .join(CLOSED)
            .join(format!("{}.{at}.json", closed.name));

        // left behind, it is only a second record of the same armada
        drop(std::fs::remove_file(record));
    }

    Ok(out)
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
    update(ctx, name, |armada| {
        // closed or removed while this change waited for the lock
        if armada.name.is_empty() {
            return Err(Failure::say(format!("no armada '{name}'")));
        }

        change(armada)
    })
}

pub(crate) fn remove(ctx: &Ctx<'_>, name: &str) -> Result<(), Failure> {
    let file = path(ctx, name)?;

    std::fs::remove_file(&file).map_err(|fault| unread(name, &file, &fault))?;
    Ok(())
}
