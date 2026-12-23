//! `cargo xtask release-next <last-tag>`: the next release version, from the conventional commits on stdin.
//!
//! The release workflow pipes `git log --format=%B%x00 <last-tag>..HEAD` in; each NUL ends one commit message.
//! `fix` and `perf` release a patch, `feat` a minor, and a `!` after the type or a `BREAKING CHANGE:` line a major.

use thiserror::Error;

/// The tag the next version is counted from is not `vX.Y.Z`.
#[derive(Debug, Error)]
#[error("release: {0:?} is not a vX.Y.Z tag")]
pub(crate) struct BadTag(String);

/// How far a commit moves the version; the largest bump of the range wins.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Bump {
    /// `fix` or `perf`.
    Patch,
    /// `feat`.
    Minor,
    /// A breaking change.
    Major,
}

/// The type of a conventional subject (`feat(scope)!: x` gives `feat`) and whether it carries a `!`.
fn parse_subject(subject: &str) -> Option<(&str, bool)> {
    let (head, _) = subject.split_once(':')?;
    let (head, bang) = head
        .strip_suffix('!')
        .map_or((head, false), |rest| (rest, true));
    let kind = head.split_once('(').map_or(head, |(kind, _)| kind);

    (!kind.is_empty() && kind.chars().all(|ch| ch.is_ascii_lowercase())).then_some((kind, bang))
}

/// The bump one commit message asks for, if any.
fn bump_of(message: &str) -> Option<Bump> {
    let subject = message.lines().next().unwrap_or_default();
    let breaking_note = message.lines().any(|line| {
        let line = line.trim_start_matches(['*', '-', ' ']);

        line.starts_with("BREAKING CHANGE:") || line.starts_with("BREAKING-CHANGE:")
    });
    let (kind, bang) = parse_subject(subject)?;

    if bang || breaking_note {
        return Some(Bump::Major);
    }

    match kind {
        "feat" => Some(Bump::Minor),
        "fix" | "perf" => Some(Bump::Patch),
        _ => None,
    }
}

fn parse_version(tag: &str) -> Result<[u64; 3], BadTag> {
    let bad = || BadTag(tag.to_owned());
    let mut parts = tag.strip_prefix('v').ok_or_else(bad)?.split('.');
    let mut next = || -> Result<u64, BadTag> {
        parts
            .next()
            .and_then(|part| part.parse().ok())
            .ok_or_else(bad)
    };
    let version = [next()?, next()?, next()?];

    if parts.next().is_some() {
        return Err(bad());
    }

    Ok(version)
}

/// The next version, without the `v`, or `None` when no commit since `last_tag` releases.
///
/// `manifest` is the version the root `Cargo.toml` declares. When it is ahead of `last_tag` (a deliberate jump, or a bump committed by a release
/// that did not finish), the next release is that version, whatever the commits ask.
///
/// # Errors
/// `last_tag` is not `vX.Y.Z`.
pub(crate) fn next_version(
    last_tag: &str,
    log: &str,
    manifest: Option<&str>,
) -> Result<Option<String>, BadTag> {
    let [major, minor, patch] = parse_version(last_tag)?;
    let bump = log
        .split('\0')
        .map(str::trim_start)
        .filter_map(bump_of)
        .max();
    let ahead = manifest.filter(|text| {
        parse_version(&format!("v{text}")).is_ok_and(|parsed| parsed > [major, minor, patch])
    });

    if let Some(declared) = ahead {
        return Ok(bump.map(|_| declared.to_owned()));
    }

    Ok(bump.map(|bump| match bump {
        Bump::Major => format!("{}.0.0", major.saturating_add(1)),
        Bump::Minor => format!("{major}.{}.0", minor.saturating_add(1)),
        Bump::Patch => format!("{major}.{minor}.{}", patch.saturating_add(1)),
    }))
}
