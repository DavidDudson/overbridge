//! `overbridge migrate`: apply, in order, every migration not yet recorded in `<root>/.overbridge/migrations.json`.
//! A migration only plans [`Change`]s; this crate previews or applies them, all of one migration or none of it.

mod apply;
pub mod changelog;
mod error;
mod registry;
mod unread_keys;

use std::path::{Path, PathBuf};

use ob_fs::{LockPolicy, MetaDir, StateLock, SystemPace};
use serde::{Deserialize, Serialize};

pub use crate::error::MigrateError;
pub use crate::registry::MIGRATIONS;

pub const ROUTES: &[&[&str]] = &[&["migrate"]];

#[derive(Debug, Clone, Copy)]
pub struct Migration {
    /// Recorded once applied, so it never changes.
    pub id: &'static str,
    pub summary: &'static str,
    pub guide: &'static str,
    /// Serves a breaking change behind `ob_proc::next_major`: skipped, and not recorded, while the gate is off.
    pub gated: bool,
    /// Reads only. It may run again after an interrupted apply, so it plans nothing for data already migrated.
    pub plan: fn(&Paths) -> Result<Vec<Change>, MigrateError>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    Write {
        path: PathBuf,
        contents: String,
    },
    Remove {
        path: PathBuf,
    },
    /// What the user must do by hand.
    Manual {
        step: String,
    },
}

#[derive(Debug, Clone)]
pub struct Paths {
    pub root: PathBuf,
    pub home: PathBuf,
}

/// What this binary ships that `migrate` compares a user's record with.
#[derive(Debug, Clone, Copy)]
pub struct Release<'release> {
    pub migrations: &'release [Migration],
    /// Changelog entries as `(id, source)`.
    pub entries: &'release [(&'release str, &'release str)],
}

#[derive(Debug, Clone, Copy)]
pub struct Gates {
    pub next_major: bool,
    pub under_agent: bool,
}

#[derive(Clone, Copy)]
pub struct Io<'io> {
    pub out: &'io dyn Fn(&str),
    pub err: &'io dyn Fn(&str),
}

impl std::fmt::Debug for Io<'_> {
    fn fmt(&self, file: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        file.debug_struct("Io").finish_non_exhaustive()
    }
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Record {
    applied: Vec<String>,
    /// Changelog entries already announced; absent before the first run that knew of them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    seen: Option<Vec<String>>,
}

#[must_use]
/// `words` start with `migrate`; returns the exit code.
pub fn run(
    paths: &Paths,
    release: Release<'_>,
    gates: Gates,
    io: &Io<'_>,
    words: &[String],
) -> i32 {
    let dry_run = match words.get(1..).unwrap_or_default() {
        [] => Ok(false),
        [flag] if flag == "--dry-run" => Ok(true),
        _ => Err(MigrateError::Usage),
    };

    dry_run
        .and_then(|dry| migrate(paths, release, gates, io, dry))
        .map_or_else(
            |fail| {
                (io.err)(&format!("overbridge: {fail}"));

                1
            },
            |()| 0,
        )
}

/// What an ordinary command runs first, so an upgrade no command announced (`nix flake update`) still migrates.
///
/// Says nothing when nothing is pending. `unattended` (no person reads this run, or an agent made it) is only asked when
/// something is, as it can read every process. A migration with a manual step waits for `migrate`, so the step is not
/// recorded as done before anyone saw it. A failure is rolled back, reported and tried again next time.
pub fn auto(
    paths: &Paths,
    migrations: &[Migration],
    next_major: bool,
    unattended: impl FnOnce() -> bool,
    io: &Io<'_>,
) {
    let done = MetaDir::open(&paths.root)
        .map_err(MigrateError::from)
        .and_then(|meta| {
            let file = meta.as_ref().join("migrations.json");

            if pending(migrations, next_major, &read(&file)?)
                .next()
                .is_none()
                || unattended()
            {
                return Ok(());
            }

            apply_pending(paths, migrations, next_major, Manual::Wait, io)
        });

    if let Err(fail) = done {
        (io.err)(&format!("overbridge: automatic migration: {fail}"));
    }
}

fn pending<'a>(
    migrations: &'a [Migration],
    next_major: bool,
    record: &Record,
) -> impl Iterator<Item = &'a Migration> {
    migrations
        .iter()
        .filter(move |one| !one.gated || next_major)
        .filter(|one| !record.applied.iter().any(|id| id == one.id))
}

fn read(file: &Path) -> Result<Record, MigrateError> {
    Ok(ob_fs::read_json(file)?.unwrap_or_default())
}

fn migrate(
    paths: &Paths,
    release: Release<'_>,
    gates: Gates,
    io: &Io<'_>,
    dry_run: bool,
) -> Result<(), MigrateError> {
    let Release {
        migrations,
        entries,
    } = release;
    let meta = MetaDir::open(&paths.root)?;
    let record = read(&meta.as_ref().join("migrations.json"))?;
    let mut waiting = pending(migrations, gates.next_major, &record).peekable();

    let idle = waiting.peek().is_none();
    let unchanged = dry_run || gates.under_agent || !unrecorded(&record, entries);

    if idle && unchanged {
        (io.out)("nothing to migrate");
        announce(&record, entries, io);

        return Ok(());
    }
    if dry_run {
        waiting.try_for_each(|one| preview(paths, one, io))?;
        announce(&record, entries, io);

        return Ok(());
    }
    if gates.under_agent {
        return Err(MigrateError::AgentRefused);
    }

    apply_pending(paths, migrations, gates.next_major, Manual::Print, io)?;
    if idle {
        (io.out)("nothing to migrate");
    }

    record_news(&paths.root, entries, io)
}

/// What to do with a migration that has a manual step.
#[derive(Debug, Clone, Copy)]
enum Manual {
    Print,
    /// Leave it, and everything after it, pending.
    Wait,
}

fn apply_pending(
    paths: &Paths,
    migrations: &[Migration],
    next_major: bool,
    by_hand: Manual,
    io: &Io<'_>,
) -> Result<(), MigrateError> {
    let meta = MetaDir::open(&paths.root)?;
    let file = meta.as_ref().join("migrations.json");
    let _lock = StateLock::acquire(&meta.state_lock(), LockPolicy::default(), &SystemPace)?;
    // Read again under the lock: another run may have applied some.
    let found = read(&file)?;
    let mut record = Record {
        applied: found.applied.clone(),
        seen: found.seen.clone(),
    };

    for one in pending(migrations, next_major, &found) {
        let changes = (one.plan)(paths).map_err(|why| why.during(one))?;
        let waits = changes
            .iter()
            .any(|change| matches!(change, Change::Manual { .. }));

        if waits && matches!(by_hand, Manual::Wait) {
            (io.out)(&format!(
                "overbridge: migration {} has steps for you: run 'overbridge migrate'",
                one.id
            ));
            break;
        }
        record.applied.push(one.id.to_owned());
        apply::apply(&changes, || Ok(ob_fs::write_json(&file, &record)?))
            .map_err(|why| why.during(one))?;
        (io.out)(&format!("applied {}: {}", one.id, one.summary));
        for change in &changes {
            if let Change::Manual { step } = change {
                (io.out)(&manual(one, step));
            }
        }
    }

    Ok(())
}

fn announce(record: &Record, entries: &[(&str, &str)], io: &Io<'_>) {
    record
        .seen
        .iter()
        .flat_map(|seen| changelog::news(entries, seen))
        .for_each(|line| (io.out)(&line));
}

fn unrecorded(record: &Record, entries: &[(&str, &str)]) -> bool {
    record.seen.as_ref().is_none_or(|seen| {
        entries
            .iter()
            .any(|(id, _)| !seen.iter().any(|one| one == id))
    })
}

/// Announces the entries not yet seen, then records them.
fn record_news(root: &Path, entries: &[(&str, &str)], io: &Io<'_>) -> Result<(), MigrateError> {
    let meta = MetaDir::open(root)?;
    let file = meta.as_ref().join("migrations.json");
    let _lock = StateLock::acquire(&meta.state_lock(), LockPolicy::default(), &SystemPace)?;
    let mut record = read(&file)?;

    announce(&record, entries, io);
    if unrecorded(&record, entries) {
        // kept ids outlive their files, so a downgrade and upgrade announces nothing twice
        let seen = record.seen.get_or_insert_default();
        for (id, _) in entries {
            if !seen.iter().any(|one| one == id) {
                seen.push((*id).to_owned());
            }
        }
        ob_fs::write_json(&file, &record)?;
    }

    Ok(())
}

/// Records this binary's entries as seen when none are recorded, so the release `upgrade` installs announces only its
/// own.
///
/// # Errors
/// When the record cannot be read or written.
pub fn remember(root: &Path, entries: &[(&str, &str)]) -> Result<(), MigrateError> {
    let meta = MetaDir::open(root)?;
    let file = meta.as_ref().join("migrations.json");
    let _lock = StateLock::acquire(&meta.state_lock(), LockPolicy::default(), &SystemPace)?;
    let mut record = read(&file)?;

    if record.seen.is_none() {
        record.seen = Some(entries.iter().map(|(id, _)| (*id).to_owned()).collect());
        ob_fs::write_json(&file, &record)?;
    }

    Ok(())
}

fn preview(paths: &Paths, one: &Migration, io: &Io<'_>) -> Result<(), MigrateError> {
    let changes = (one.plan)(paths).map_err(|why| why.during(one))?;

    (io.out)(&format!("pending {}: {}", one.id, one.summary));
    for change in &changes {
        (io.out)(&match change {
            Change::Write { path, .. } => format!("  would write {}", path.display()),
            Change::Remove { path } => format!("  would remove {}", path.display()),
            Change::Manual { step } => manual(one, step),
        });
    }

    Ok(())
}

fn manual(one: &Migration, step: &str) -> String {
    format!("  manual step: {step}\n  guide: {}", one.guide)
}
