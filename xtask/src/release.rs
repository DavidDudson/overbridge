use thiserror::Error;

#[derive(Debug, Error)]
pub(crate) enum Refused {
    #[error("release: {0:?} is not auto or any")]
    Mode(String),
    #[error("release: {0:?} is not a vX.Y.Z tag")]
    Tag(String),
    #[error("release: {0:?} is not a YYYYMMDD date")]
    Date(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    Auto,
    Any,
}

/// The subject's type and whether it carries a `!`: `feat(scope)!: x` gives `feat` and true.
fn parse_subject(subject: &str) -> Option<(&str, bool)> {
    let (head, _) = subject.split_once(':')?;
    let (head, bang) = head
        .strip_suffix('!')
        .map_or((head, false), |rest| (rest, true));
    let kind = head.split_once('(').map_or(head, |(kind, _)| kind);

    (!kind.is_empty() && kind.chars().all(|ch| ch.is_ascii_lowercase())).then_some((kind, bang))
}

fn is_fix(message: &str) -> bool {
    let subject = message.lines().next().unwrap_or_default();
    let breaking_note = message.lines().any(|line| {
        let line = line.trim_start_matches(['*', '-', ' ']);

        line.starts_with("BREAKING CHANGE:") || line.starts_with("BREAKING-CHANGE:")
    });

    !breaking_note && matches!(parse_subject(subject), Some(("fix" | "perf", false)))
}

fn parse_version(tag: &str) -> Option<[u64; 3]> {
    let mut parts = tag.strip_prefix('v')?.split('.');
    let mut next = || parts.next()?.parse::<u64>().ok();
    let version = [next()?, next()?, next()?];

    parts.next().is_none().then_some(version)
}

fn parse_date(date: &str) -> Option<(u64, u64)> {
    if date.len() != 8 || !date.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }

    let year = date.get(..4)?.parse().ok()?;
    let month = date.get(4..6)?.parse().ok()?;

    (1..=12).contains(&month).then_some((year, month))
}

pub(crate) fn next_version(
    mode: &str,
    last_tag: &str,
    date: &str,
    log: &str,
) -> Result<Option<String>, Refused> {
    let mode = match mode {
        "auto" => Mode::Auto,
        "any" => Mode::Any,
        _ => return Err(Refused::Mode(mode.to_owned())),
    };
    let [major, minor, patch] =
        parse_version(last_tag).ok_or_else(|| Refused::Tag(last_tag.to_owned()))?;
    let (year, month) = parse_date(date).ok_or_else(|| Refused::Date(date.to_owned()))?;
    let mut messages = log
        .split('\0')
        .map(str::trim_start)
        .filter(|message| !message.is_empty());
    let releases = match mode {
        Mode::Auto => messages.any(is_fix),
        Mode::Any => messages.next().is_some(),
    };

    Ok(releases.then(|| {
        if (major, minor) == (year, month) {
            format!("{year}.{month}.{}", patch.saturating_add(1))
        } else {
            format!("{year}.{month}.0")
        }
    }))
}
