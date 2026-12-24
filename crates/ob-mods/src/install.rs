//! `mods install`: clone or link a mod, check it, and add it to the marketplace.

use std::fs;
use std::path::Path;

use crate::deps::Deps;
use crate::fail::{Fail, Res};
use crate::model::{
    MANIFEST, MODS_MARKETPLACE, exists_or_link, is_link, list_mods, read_manifest, resolve,
    valid_name, write_marketplace,
};

/// Whether `source` is a git URL rather than a local folder.
pub(crate) fn is_git_url(source: &str) -> bool {
    let schemes = ["http://", "https://", "ssh://", "git://", "file://"];
    let scp_like = || {
        source.split_once('@').is_some_and(|(user, rest)| {
            let word = |text: &str| {
                !text.is_empty()
                    && text
                        .chars()
                        .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '.' | '-'))
            };

            word(user) && rest.split_once(':').is_some_and(|(host, _)| word(host))
        })
    };

    schemes.iter().any(|scheme| source.starts_with(scheme)) || scp_like()
}

/// The folder name a source installs to when no `--name` is given: its last path segment, without `.git`.
fn default_name(source: &str) -> String {
    let trimmed = source.trim_end_matches('/');
    let after_colon = trimmed.rsplit_once(':').map_or(trimmed, |(_, rest)| rest);
    let last = after_colon.rsplit('/').next().unwrap_or_default();

    last.strip_suffix(".git").unwrap_or(last).to_owned()
}

/// Remove a mod's folder, or only the link to a linked one.
pub(crate) fn remove_folder(path: &Path) -> Res<()> {
    let removed = if is_link(path) {
        fs::remove_file(path)
    } else {
        fs::remove_dir_all(path)
    };

    // a folder that is already gone is the state wanted; any other failure leaves it on disk
    match removed {
        Err(err) if err.kind() != std::io::ErrorKind::NotFound => Err(Fail::io(&err)),
        _ => Ok(()),
    }
}

/// Why the mod in `dir` may not load, or none.
pub(crate) fn check_mod(deps: &Deps<'_>, dir: &Path, folder: &str) -> Option<String> {
    let (Some(plugin), _) = read_manifest(dir) else {
        return Some(format!(
            "it has no {MANIFEST} with a name, so it is not a Claude Code plugin"
        ));
    };
    let validation = deps.run(
        &["claude", "plugin", "validate", &dir.to_string_lossy()],
        None,
    );

    if !validation.ok {
        return Some(format!(
            "claude plugin validate rejects it:\n{}",
            validation.combined()
        ));
    }

    list_mods(deps.dir)
        .into_iter()
        .find(|other| other.folder != folder && other.plugin.as_deref() == Some(plugin.as_str()))
        .map(|clash| {
            format!(
                "the mod in {} already has the plugin name '{plugin}'. Remove one with 'overbridge mods rm {}'",
                clash.dir.display(),
                clash.folder
            )
        })
}

/// Clone or link `source` to `dest`, then check it.
fn fetch_and_check(deps: &Deps<'_>, source: &str, dest: &Path, folder: &str) -> Res<()> {
    let problem = if is_git_url(source) {
        let clone = deps.run(&["git", "clone", source, &dest.to_string_lossy()], None);

        (!clone.ok).then(|| format!("git clone {source} failed:\n{}", clone.combined()))
    } else {
        std::os::unix::fs::symlink(resolve(source), dest).map_err(|err| Fail::io(&err))?;

        None
    };

    problem
        .or_else(|| check_mod(deps, dest, folder))
        .map_or(Ok(()), |why| {
            Err(Fail::new(format!("{source} was not installed: {why}")))
        })
}

fn validate_request(deps: &Deps<'_>, source: &str, folder: &str) -> Res<()> {
    if !valid_name(folder) {
        return Err(Fail::new(format!(
            "'{folder}' is not a valid mod name: use letters, digits, '.', '_' and '-', starting with a letter or digit. Pass one with --name."
        )));
    }
    let dest = deps.dir.join(folder);

    if exists_or_link(&dest) {
        return Err(Fail::new(format!(
            "a mod named '{folder}' is already installed at {}. Remove it with 'overbridge mods rm {folder}' or pick another --name.",
            dest.display()
        )));
    }
    if !is_git_url(source) && !resolve(source).exists() {
        return Err(Fail::new(format!(
            "{} does not exist. Pass a git URL or a folder holding {MANIFEST}",
            resolve(source).display()
        )));
    }

    Ok(())
}

/// `mods install <git-url|path> [--name x]`.
pub(crate) fn install(deps: &Deps<'_>, source: &str, name: Option<&str>) -> Res<()> {
    let folder = name.map_or_else(|| default_name(source), str::to_owned);

    validate_request(deps, source, &folder)?;
    let dest = deps.dir.join(&folder);

    fs::create_dir_all(deps.dir).map_err(|err| Fail::io(&err))?;
    if let Err(problem) = fetch_and_check(deps, source, &dest, &folder) {
        if let Err(leftover) = remove_folder(&dest) {
            deps.say(&format!(
                "warning: could not remove {}: {}",
                dest.display(),
                leftover.0
            ));
        }
        if let Err(cleanup) = write_marketplace(deps.dir, &[], std::slice::from_ref(&folder)) {
            deps.say(&format!(
                "warning: could not update the marketplace after removing {}: {}",
                dest.display(),
                cleanup.0
            ));
        }

        return Err(problem);
    }
    write_marketplace(deps.dir, std::slice::from_ref(&folder), &[])?;
    let plugin = list_mods(deps.dir)
        .into_iter()
        .find(|found| found.folder == folder)
        .ok_or_else(|| {
            Fail::new(format!(
                "{} vanished while it was being installed",
                dest.display()
            ))
        })?
        .plugin
        .unwrap_or_default();

    deps.say(&format!(
        "installed {folder} ({plugin}@{MODS_MARKETPLACE}) from {source}. Each workspace Claude started from now on loads it"
    ));

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{default_name, is_git_url};
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    #[rstest]
    #[case("https://github.com/o/mod.git", true)]
    #[case("git@github.com:o/mod.git", true)]
    #[case("file:///x", true)]
    #[case("./mod", false)]
    #[case("/home/a/mod", false)]
    #[case("a@b", false)]
    fn git_urls_are_told_from_folders(#[case] source: &str, #[case] want: bool) {
        assert_eq!(is_git_url(source), want);
    }

    #[rstest]
    #[case("https://github.com/o/mod.git", "mod")]
    #[case("git@github.com:o/my-mod.git", "my-mod")]
    #[case("/home/a/mod/", "mod")]
    #[case("git@host:mod", "mod")]
    fn the_default_name_is_the_last_segment(#[case] source: &str, #[case] want: &str) {
        assert_eq!(default_name(source), want);
    }
}
