//! Build identity and who may replace whom: port of `src/version.ts`.

/// The identity a client and the server compare.
#[derive(Debug, Clone, PartialEq)]
pub struct BuildId {
    pub version: String,
    /// Seconds since epoch; absent on a build without one (a dev checkout).
    pub build_time: Option<f64>,
}

/// The version to show: the injected rev, else `dev`. The TS server also reads `package.json`; a daemon has none.
#[must_use]
pub fn resolve_version(env_version: Option<&str>) -> String {
    match env_version {
        Some(value) if !value.is_empty() => value.to_owned(),
        _ => "dev".to_owned(),
    }
}

/// A build time (seconds since epoch) from a header or the environment; anything not a positive number is none.
#[must_use]
pub fn parse_build_time(raw: Option<&str>) -> Option<f64> {
    let count: f64 = raw?.trim().parse().ok()?;
    (count.is_finite() && count > 0.0).then_some(count)
}

/// `vMAJOR.MINOR.PATCH` as three numbers; a rev, `dev` or a prerelease has none.
fn release_parts(version: &str) -> Option<(u64, u64, u64)> {
    let mut parts = version.strip_prefix('v')?.split('.');
    let mut next = || {
        let item = parts.next()?;
        (!item.is_empty() && item.bytes().all(|right| right.is_ascii_digit()))
            .then(|| item.parse::<u64>().ok())
            .flatten()
    };
    let parsed = (next()?, next()?, next()?);
    parts.next().is_none().then_some(parsed)
}

/// Whether `candidate` is a later release than `current`. A rev or `dev` on either side is never newer.
#[must_use]
pub(crate) fn is_newer_release(candidate: &str, current: &str) -> bool {
    match (release_parts(candidate), release_parts(current)) {
        (Some(left), Some(right)) => left > right,
        _ => false,
    }
}

/// Whether `client` may replace `server`: its build time is later when both have one, else its release version is.
/// One ordering decides, so two builds can never each count as newer than the other.
#[must_use]
pub fn should_replace(client: &BuildId, server: &BuildId) -> bool {
    match (client.build_time, server.build_time) {
        (Some(item), Some(text)) => item > text,
        _ => is_newer_release(&client.version, &server.version),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rstest::rstest;

    fn id(version: &str, build_time: Option<f64>) -> BuildId {
        BuildId {
            version: version.to_owned(),
            build_time,
        }
    }

    #[rstest]
    #[case(Some("3870b2a"), "3870b2a")]
    #[case(Some(""), "dev")]
    #[case(None, "dev")]
    fn resolves_version(#[case] env: Option<&str>, #[case] want: &str) {
        assert_eq!(resolve_version(env), want, "env {env:?}");
    }

    #[rstest]
    #[case(Some("1763200000"), Some(1_763_200_000.0))]
    #[case(None, None)]
    #[case(Some(""), None)]
    #[case(Some("0"), None)]
    #[case(Some("-5"), None)]
    #[case(Some("soon"), None)]
    #[case(Some("NaN"), None)]
    #[case(Some("inf"), None)]
    fn parses_build_time(#[case] raw: Option<&str>, #[case] want: Option<f64>) {
        assert_eq!(parse_build_time(raw), want, "raw {raw:?}");
    }

    #[rstest]
    #[case("v1.54.0", "v1.49.0", true)]
    #[case("v2.0.0", "v1.99.99", true)]
    #[case("v1.49.1", "v1.49.0", true)]
    #[case("v1.10.0", "v1.9.0", true)]
    #[case("v1.49.0", "v1.49.0", false)]
    #[case("v1.49.0", "v1.54.0", false)]
    #[case("v1.99.0", "v2.0.0", false)]
    #[case("v1.48.9", "v1.49.0", false)]
    #[case("3870b2a", "v1.0.0", false)]
    #[case("v2.0.0", "3870b2a", false)]
    #[case("dev", "v1.0.0", false)]
    #[case("v2.0.0", "dev", false)]
    #[case("v2.0.0-beta.1", "v1.0.0", false)]
    #[case("v2.0.0.1", "v1.0.0", false)]
    fn orders_releases(#[case] candidate: &str, #[case] current: &str, #[case] newer: bool) {
        assert_eq!(
            is_newer_release(candidate, current),
            newer,
            "{candidate} vs {current}"
        );
    }

    #[rstest]
    #[case(id("abc", Some(2.0)), id("def", Some(1.0)), true)]
    #[case(id("v1.2.0", None), id("v1.1.0", Some(5.0)), true)]
    #[case(id("abc", Some(2.0)), id("def", None), false)]
    #[case(id("v1.1.0", Some(1.0)), id("v1.2.0", Some(2.0)), false)]
    #[case(id("v1.2.0", Some(100.0)), id("v1.1.0", Some(200.0)), false)]
    #[case(id("v1.1.0", Some(200.0)), id("v1.2.0", Some(100.0)), true)]
    #[case(id("v1.2.0", Some(100.0)), id("v1.1.0", Some(100.0)), false)]
    #[case(id("v1.2.0", Some(5.0)), id("v1.1.0", None), true)]
    fn decides_replacement(#[case] client: BuildId, #[case] server: BuildId, #[case] want: bool) {
        assert_eq!(
            should_replace(&client, &server),
            want,
            "{client:?} vs {server:?}"
        );
    }
}
