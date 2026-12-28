//! The GitHub release archive: find the latest, download, verify and swap it into an install folder.

use std::fmt::Write as _;
use std::fs;
use std::path::Path;

use serde_json::Value;
use sha2::{Digest as _, Sha256};

use crate::deps::Deps;
use crate::fail::{Fail, Res};
use crate::upgrade::stdout_of;

const REPOSITORY: &str = env!("CARGO_PKG_REPOSITORY");

/// What every archive must hold. The binaries are files; the plugins are a folder beside them.
const PARTS: [&str; 4] = ["ob", "obd", "ob-hook", "share/overbridge"];

/// Replaced when the archive has them: an older release, which `upgrade <version>` can still install, has none.
const OPTIONAL: [&str; 1] = ["ob-gui"];

fn all_parts() -> impl Iterator<Item = &'static str> {
    PARTS.into_iter().chain(OPTIONAL)
}

/// The release target of this build.
fn target() -> Res<&'static str> {
    match (std::env::consts::ARCH, std::env::consts::OS) {
        ("x86_64", "linux") => Ok("x86_64-linux"),
        ("aarch64", "linux") => Ok("aarch64-linux"),
        ("aarch64", "macos") => Ok("aarch64-darwin"),
        (arch, os) => Err(Fail(format!(
            "no release archive is built for {arch}-{os}. Build from source: {REPOSITORY}"
        ))),
    }
}

/// The newest release that is not a pre-release.
pub(crate) fn latest(deps: &Deps<'_>) -> Res<String> {
    let api = REPOSITORY.replace("//github.com/", "//api.github.com/repos/");
    let url = format!("{api}/releases/latest");
    let body = stdout_of(deps, &["curl", "-fsSL", &url])?;

    serde_json::from_str::<Value>(&body)
        .ok()
        .and_then(|release| {
            release
                .get("tag_name")?
                .as_str()
                .map(|tag| tag.trim_start_matches('v').to_owned())
        })
        .ok_or_else(|| Fail(format!("{url} named no release")))
}

fn io_fail(path: &Path) -> impl Fn(std::io::Error) -> Fail {
    move |err| Fail(format!("{}: {err}", path.display()))
}

/// `published` is a `shasum` line: the hash, then the file name.
fn verify(archive: &Path, published: &Path) -> Res<()> {
    let bytes = fs::read(archive).map_err(io_fail(archive))?;
    let want = fs::read_to_string(published).map_err(io_fail(published))?;
    let got = Sha256::digest(&bytes)
        .iter()
        .fold(String::new(), |mut hex, byte| {
            // writing to a String cannot fail
            write!(hex, "{byte:02x}").unwrap_or_default();
            hex
        });

    if want.split_whitespace().next() == Some(got.as_str()) {
        Ok(())
    } else {
        Err(Fail(format!(
            "{} does not match its published sha256, so nothing was installed",
            archive.display()
        )))
    }
}

/// Keeps what is at `from` under `old`, then puts `new` there. A binary is replaced by one rename, so a hook
/// never finds it missing.
fn replace(new: &Path, from: &Path, old: &Path) -> Res<()> {
    if let Some(dir) = old.parent() {
        fs::create_dir_all(dir).map_err(io_fail(dir))?;
    }
    if from.is_dir() {
        ob_fs::move_path(from, old).map_err(|err| Fail(err.to_string()))?;
    } else if from.exists() {
        // only a whole copy gets the name `restore` looks for
        let partial = old.with_extension("partial");

        fs::copy(from, &partial).map_err(io_fail(&partial))?;
        ob_fs::move_path(&partial, old).map_err(|err| Fail(err.to_string()))?;
    }
    if let Some(dir) = from.parent() {
        fs::create_dir_all(dir).map_err(io_fail(dir))?;
    }

    if !new.exists() {
        return fs::remove_file(from).map_err(io_fail(from));
    }

    ob_fs::move_path(new, from).map_err(|err| Fail(err.to_string()))
}

/// Puts back what `replace` kept.
fn restore(dir: &Path, old: &Path, part: &str) -> Res<()> {
    let (kept, at) = (old.join(part), dir.join(part));

    if !kept.exists() {
        return Ok(());
    }
    if at.is_dir() {
        fs::remove_dir_all(&at).map_err(io_fail(&at))?;
    }

    ob_fs::move_path(&kept, &at).map_err(|err| Fail(err.to_string()))
}

/// All of the parts, or none of them.
fn swap(new: &Path, dir: &Path, old: &Path) -> Res<()> {
    if let Some(missing) = PARTS.iter().find(|part| !new.join(part).exists()) {
        return Err(Fail(format!(
            "the archive has no {missing}, so nothing was installed"
        )));
    }

    // one the new archive lacks goes too, so a downgrade keeps no newer binary
    let changed = OPTIONAL
        .into_iter()
        .filter(|part| new.join(part).exists() || dir.join(part).exists());

    PARTS.into_iter().chain(changed).try_for_each(|part| {
        replace(&new.join(part), &dir.join(part), &old.join(part)).map_err(|why| {
            // `restore` leaves a part that was never kept, so every part is safe to ask for
            let stuck: Vec<String> = all_parts()
                .filter_map(|done| restore(dir, old, done).err())
                .map(|fail| fail.0)
                .collect();

            if stuck.is_empty() {
                why
            } else {
                Fail(format!(
                    "{}\ncould not put back, so copy these from {}: {}",
                    why.0,
                    old.display(),
                    stuck.join("; ")
                ))
            }
        })
    })
}

fn fetch(deps: &Deps<'_>, url: &str, to: &Path) -> Res<()> {
    stdout_of(deps, &["curl", "-fsSL", "-o", &to.to_string_lossy(), url]).map(drop)
}

fn download_and_swap(deps: &Deps<'_>, dir: &Path, version: &str, staging: &Path) -> Res<()> {
    let name = format!("overbridge-v{version}-{}", target()?);
    let url = format!("{REPOSITORY}/releases/download/v{version}/{name}.tar.gz");
    let archive = staging.join(format!("{name}.tar.gz"));
    let published = staging.join(format!("{name}.tar.gz.sha256"));

    fetch(deps, &url, &archive)?;
    fetch(deps, &format!("{url}.sha256"), &published)?;
    verify(&archive, &published)?;
    stdout_of(
        deps,
        &[
            "tar",
            "-xzf",
            &archive.to_string_lossy(),
            "-C",
            &staging.to_string_lossy(),
        ],
    )?;

    swap(&staging.join(name), dir, &staging.join("old"))
}

/// Downloads into a folder inside `dir`, so each swap is a rename on one filesystem.
pub(crate) fn install(deps: &Deps<'_>, dir: &Path, version: &str, stamp: &str) -> Res<()> {
    let staging = dir.join(format!(".upgrade-{stamp}"));

    fs::create_dir_all(&staging).map_err(io_fail(&staging))?;
    let done = download_and_swap(deps, dir, version, &staging);

    // kept parts are the only copy when one could not be put back
    if done.is_ok() || !all_parts().any(|part| staging.join("old").join(part).exists()) {
        // a leftover download folder changes nothing
        drop(fs::remove_dir_all(&staging));
    }

    done
}
