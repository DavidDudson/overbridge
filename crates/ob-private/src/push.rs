//! What a push publishes: ref names, commit and tag messages, and the lines and paths its commits add.

use crate::gate::{Gate, Refusal};

/// Runs `git` in the pushing repo; `None` when it fails.
pub type Git<'a> = &'a dyn Fn(&[&str]) -> Option<String>;

/// The `pre-push` hook's line for one ref.
struct Update<'a> {
    local_sha: &'a str,
    name: &'a str,
    remote_sha: &'a str,
}

fn zero(sha: &str) -> bool {
    sha.bytes().all(|byte| byte == b'0')
}

fn updates(refs: &str) -> impl Iterator<Item = Update<'_>> {
    refs.lines().filter_map(|line| {
        let mut words = line.split_whitespace();
        let (_, local_sha) = (words.next()?, words.next()?);
        let (name, remote_sha) = (words.next()?, words.next()?);

        Some(Update {
            local_sha,
            name,
            remote_sha,
        })
    })
}

/// The lines a patch adds.
fn added(patch: &str) -> String {
    patch
        .lines()
        .filter_map(|line| line.strip_prefix('+').filter(|_| !line.starts_with("+++ ")))
        .collect::<Vec<_>>()
        .join("\n")
}

/// The revisions the remote does not have yet. A push to a bare URL has no tracking refs to leave out.
fn range(update: &Update<'_>, remote: &str, url: &str, git: Git<'_>) -> Vec<String> {
    let known = !zero(update.remote_sha)
        && git(&[
            "cat-file",
            "-e",
            &format!("{}^{{commit}}", update.remote_sha),
        ])
        .is_some();

    if known {
        return vec![format!("{}..{}", update.remote_sha, update.local_sha)];
    }
    if remote == url {
        return vec![update.local_sha.to_owned()];
    }

    vec![
        update.local_sha.to_owned(),
        "--not".to_owned(),
        format!("--remotes={remote}"),
    ]
}

/// What one ref update publishes: texts, and the binary files as (path, blob).
struct Published {
    texts: Vec<(&'static str, String)>,
    binaries: Vec<(String, String)>,
}

/// The paths of a `--raw --numstat` listing, and which of them are binary, as (path, blob).
fn listed(listing: &str) -> (String, Vec<(String, String)>) {
    let raw: Vec<(&str, &str)> = listing
        .lines()
        .filter_map(|line| {
            let (meta, path) = line.strip_prefix(':')?.split_once('\t')?;

            Some((path, meta.split_whitespace().nth(3)?))
        })
        .filter(|(_, blob)| !zero(blob))
        .collect();
    let binaries = listing
        .lines()
        .filter_map(|line| line.strip_prefix("-\t-\t"))
        .filter_map(|path| raw.iter().find(|(name, _)| *name == path))
        .map(|&(path, blob)| (path.to_owned(), blob.to_owned()))
        .collect();
    let paths: Vec<&str> = raw.iter().map(|&(path, _)| path).collect();

    (paths.join("\n"), binaries)
}

/// `None` when git cannot say.
fn published(update: &Update<'_>, remote: &str, url: &str, git: Git<'_>) -> Option<Published> {
    let revisions = range(update, remote, url, git);
    let log = |options: &[&str]| {
        let args: Vec<&str> = ["-c", "core.quotepath=false", "log"]
            .into_iter()
            .chain(options.iter().copied())
            .chain(revisions.iter().map(String::as_str))
            .collect();

        git(&args)
    };
    let messages = log(&["--format=%B"])?;
    let patch = log(&[
        "--format=",
        "--patch",
        "--no-color",
        "--no-ext-diff",
        "--no-textconv",
        "--diff-merges=remerge",
    ])?;
    let listing = log(&[
        "--format=",
        "--raw",
        "--numstat",
        "--no-abbrev",
        "--no-renames",
        "--diff-merges=remerge",
    ])?;
    let (paths, binaries) = listed(&listing);
    let tag = if update.name.starts_with("refs/tags/")
        && git(&["cat-file", "-t", update.local_sha])?.trim() == "tag"
    {
        git(&["cat-file", "tag", update.local_sha])?
    } else {
        String::new()
    };

    Some(Published {
        texts: vec![
            ("ref name", update.name.to_owned()),
            ("commit message", messages),
            ("added lines", added(&patch)),
            ("added paths", paths),
            ("tag", tag),
        ],
        binaries,
    })
}

/// Whether the refs a `pre-push` hook lists on stdin may go to `url`. A push to a folder publishes nothing.
///
/// # Errors
/// As [`Gate::check`], and when git cannot list what a public repo would get.
pub fn check(
    gate: &Gate<'_>,
    remote: &str,
    url: &str,
    refs: &str,
    git: Git<'_>,
) -> Result<(), Refusal> {
    if url.starts_with(['/', '.']) || url.starts_with("file:") {
        return Ok(());
    }
    let target = url
        .parse::<ob_ids::GithubRepo>()
        .ok()
        .map(|repo| repo.to_string());
    let target = target.as_deref();

    if gate.is_private(target) {
        return Ok(());
    }

    updates(refs)
        .filter(|update| !zero(update.local_sha))
        .try_for_each(|update| {
            let sends = published(&update, remote, url, git)
                .ok_or_else(|| Refusal::Unreadable("commits".to_owned()))?;
            let fields: Vec<(&str, &str)> = sends
                .texts
                .iter()
                .map(|(field, text)| (*field, text.as_str()))
                .collect();

            gate.check(target, &fields)?;
            sends
                .binaries
                .iter()
                .try_for_each(|(path, blob)| gate.check_binary(target, path, blob))
        })
}

#[cfg(test)]
mod tests {
    use std::time::SystemTime;

    use pretty_assertions::assert_eq;
    use serde_json::json;

    use super::*;
    use crate::visibility::Visibility;

    #[rstest::rstest]
    #[case::message("fix for vault", "", true)]
    #[case::added_line("fix", "+++ b/a.md\n+ask vault\n", true)]
    #[case::added_path("fix", ":000000 100644 0 1a A\tvault/a.md\n", true)]
    #[case::binary("fix", ":000000 100644 0 1a A\ta.png\n-\t-\ta.png\n", true)]
    #[case::removed_line("fix", "--- a/a.md\n-ask vault\n", false)]
    fn a_push_is_judged_by_what_it_adds(
        #[case] message: &str,
        #[case] patch: &str,
        #[case] refused: bool,
    ) {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(
            root.path().join("repos.toml"),
            "[repos.vault]\nurl = 'git@github.com:jdoe/vault.git'\n",
        )
        .unwrap();
        let config = json!({});
        let lookup = |slug: &str| {
            Some(if slug == "jdoe/vault" {
                Visibility::Private
            } else {
                Visibility::Public
            })
        };
        let gate = Gate {
            root: root.path(),
            config: &config,
            home: None,
            user: None,
            now: SystemTime::UNIX_EPOCH,
            lookup: &lookup,
        };
        let git = |args: &[&str]| {
            Some(
                if args.contains(&"--patch") || args.contains(&"--raw") {
                    patch
                } else {
                    message
                }
                .to_owned(),
            )
        };

        let got = check(
            &gate,
            "origin",
            "git@github.com:jdoe/tool.git",
            "refs/heads/x 1111 refs/heads/x 0000\n",
            &git,
        );

        assert_eq!(got.is_err(), refused, "{got:?}");
    }
}
