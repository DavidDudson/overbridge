//! `guard apply` and `guard reject`: the user's half of a proposal. Only the user decides, from a terminal outside an agent.

use std::fs;
use std::io::Write as _;
use std::os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _, PermissionsExt as _};
use std::path::Path;

use ob_fs::{LockPolicy, StateLock, SystemPace, f64_from_i64};
use sha2::{Digest as _, Sha256};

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

/// What taking the decision lock found.
enum Claim {
    /// The proposal is still open: hold the lock until the decision is written.
    Held(StateLock),
    /// Another terminal decided it first: say so.
    Settled(Reply),
}

/// Take the lock every decision is made under, then look again: another terminal may have decided `found` while the user was reading.
fn claim(env: &Env<'_>, found: &Proposal) -> Result<Claim, Failure> {
    let lock = StateLock::acquire(
        &env.meta.join("proposals").join("decide.lock"),
        LockPolicy::default(),
        &SystemPace,
    )
    .map_err(|err| Failure::new(err.to_string()))?;

    Ok(match read(env.meta, &found.id) {
        Some(now) if !now.status.is_open() => Claim::Settled(Reply::said(
            1,
            &format!(
                "proposal {} is already {}",
                short(&found.id),
                now.status.word()
            ),
        )),
        _ => Claim::Held(lock),
    })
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

/// What a person reads of a proposal, as the lowercase hex SHA-256 of its diff (empty when it has none): a decision made in a frontend
/// carries it, so a proposal that changed since it was shown decides nothing.
#[must_use]
pub(crate) fn digest_of(diff: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";

    Sha256::digest(diff.as_bytes())
        .iter()
        .flat_map(|byte| [byte >> 4, byte & 15])
        .map(|nibble| char::from(HEX.get(usize::from(nibble)).copied().unwrap_or(b'0')))
        .collect()
}

/// How a decision was confirmed: at the terminal, or by the frontend that showed the diff with this digest.
#[derive(Clone, Copy)]
enum Confirmed<'seen> {
    Asked,
    Shown(&'seen str),
}

const CHANGED: &str = "the proposal changed since it was shown: look again";

fn reject(env: &Env<'_>, found: &Proposal, how: Confirmed<'_>) -> Result<Reply, Failure> {
    let diff = shown(env, found)?;
    let question = describe(found, diff.as_deref(), env.now_ms)
        .into_iter()
        .chain([String::new(), "Reject this proposal? [y/N] ".to_owned()])
        .collect::<Vec<_>>()
        .join("\n");

    match how {
        Confirmed::Asked if !(env.confirm)(&question) => {
            return Ok(Reply::said(1, "not confirmed: nothing changed"));
        }
        Confirmed::Shown(digest) if digest_of(diff.as_deref().unwrap_or_default()) != digest => {
            return Ok(Reply::said(1, CHANGED));
        }
        Confirmed::Asked | Confirmed::Shown(_) => {}
    }
    let _held = match claim(env, found)? {
        Claim::Held(lock) => lock,
        Claim::Settled(reply) => return Ok(reply),
    };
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

fn apply(env: &Env<'_>, found: &Proposal, how: Confirmed<'_>) -> Result<Reply, Failure> {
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

    match how {
        Confirmed::Asked if !(env.confirm)(&question) => {
            return Ok(Reply::said(1, "not confirmed: nothing changed"));
        }
        Confirmed::Shown(digest) if digest_of(&made.diff) != digest => {
            return Ok(Reply::said(1, CHANGED));
        }
        Confirmed::Asked | Confirmed::Shown(_) => {}
    }
    let _held = match claim(env, found)? {
        Claim::Held(lock) => lock,
        Claim::Settled(reply) => return Ok(reply),
    };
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

/// The refusal of a call an agent or an admin workspace makes.
fn refused(env: &Env<'_>, word: &str) -> Option<Reply> {
    (env.under_agent || env.admin).then(|| {
        Reply::said(
            REFUSED,
            &format!(
                "overbridge guard {word}: only the user applies or rejects a rule change. Run it from a terminal outside Claude, not in an admin workspace"
            ),
        )
    })
}

/// `guard apply-shown <id> <digest>` or `guard reject-shown <id> <digest>`: the daemon's half of a decision a person confirmed in a frontend,
/// bound to the diff they read. Refused under an agent like `apply`; the confirmation is the frontend's.
pub(crate) fn decide_shown(env: &Env<'_>, word: &str, rest: &[String]) -> Reply {
    if let Some(refusal) = refused(env, word) {
        return refusal;
    }
    let [id, digest] = rest else {
        return Reply::said(
            1,
            &format!("usage: overbridge guard {word}-shown <id> <digest>"),
        );
    };
    let found = match find(env, Some(id)) {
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
    let how = Confirmed::Shown(digest);
    let done = if word == "reject" {
        reject(env, &found, how)
    } else {
        apply(env, &found, how)
    };

    done.unwrap_or_else(|failure| Reply::thrown(&failure.0))
}

/// `guard apply <id>` or `guard reject <id>`.
pub(crate) fn decide(env: &Env<'_>, word: &str, rest: &[String]) -> Reply {
    if let Some(refusal) = refused(env, word) {
        return refusal;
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
        reject(env, &found, Confirmed::Asked)
    } else {
        apply(env, &found, Confirmed::Asked)
    };

    done.unwrap_or_else(|failure| Reply::thrown(&failure.0))
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::path::PathBuf;

    use pretty_assertions::assert_eq;

    use super::*;

    /// The digest a user approves is bound to the diff they saw: FIPS 180-2 SHA-256 of `abc`.
    #[test]
    fn digest_is_lowercase_sha256_hex() {
        assert_eq!(
            digest_of("abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    const ID: &str = "0123456789abcdef0123456789abcdef";

    thread_local! {
        static META: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
    }

    fn proposal(status: Status, decided_at: Option<f64>) -> Proposal {
        patched(status, decided_at, None)
    }

    fn patched(status: Status, decided_at: Option<f64>, patch: Option<&str>) -> Proposal {
        Proposal {
            id: ID.to_owned(),
            ws: "w".to_owned(),
            why: "y".to_owned(),
            status,
            created_at: 1.0,
            patch: patch.map(str::to_owned),
            drafted_by: None,
            decided_at,
        }
    }

    /// Answers yes after another terminal has already rejected the proposal.
    fn yes_after_a_rival_decided(_question: &str) -> bool {
        let meta = META.with(|slot| slot.borrow().clone()).unwrap();
        write(&meta, &proposal(Status::Rejected, Some(1.0))).unwrap();

        true
    }

    const CONFIG: &str = "guard:\n  read-paths:\n    - /srv/docs\n";
    const PATCH: &str = "--- a/config.yml\n+++ b/config.yml\n@@ -1,3 +1,4 @@\n guard:\n   read-paths:\n     - /srv/docs\n+    - /srv/more\n";

    #[rstest::rstest]
    #[case::reject("reject", None)]
    #[case::apply("apply", Some(PATCH))]
    fn a_proposal_decided_meanwhile_is_not_decided_twice(
        #[case] word: &str,
        #[case] patch: Option<&str>,
    ) {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("config.yml");
        fs::write(&config, CONFIG).unwrap();
        META.with(|slot| *slot.borrow_mut() = Some(dir.path().to_owned()));
        write(dir.path(), &patched(Status::Drafted, None, patch)).unwrap();
        let env = Env {
            meta: dir.path(),
            config_file: &config,
            now_ms: 5_000,
            ws: None,
            admin: false,
            under_agent: false,
            interactive: true,
            confirm: yes_after_a_rival_decided,
            new_id: || ID.to_owned(),
        };

        let reply = decide(&env, word, &[ID.to_owned()]);
        let kept = read(dir.path(), ID).unwrap();

        assert_eq!(
            (reply.code, reply.stderr, kept.status, kept.decided_at),
            (
                1,
                "proposal 01234567 is already rejected\n".to_owned(),
                Status::Rejected,
                Some(1.0)
            )
        );
        assert_eq!(fs::read_to_string(&config).unwrap(), CONFIG);
        assert!(!dir.path().join("proposals").join("decide.lock").exists());
    }
}
