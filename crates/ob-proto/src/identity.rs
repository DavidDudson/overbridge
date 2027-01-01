/// The request header a GUI window's `/events` stream carries: when the last one closes, the server stops.
pub const WINDOW_HEADER: &str = "x-overbridge-window";

/// The identity a client and the server compare.
#[derive(Debug, Clone, PartialEq)]
pub struct BuildId {
    pub version: String,
    /// Seconds since epoch; absent on a build without one (a dev checkout).
    pub build_time: Option<f64>,
}

impl BuildId {
    /// A build time (seconds since epoch) from a header or the environment; anything not a positive number is none.
    #[must_use]
    pub fn parse_time(raw: Option<&str>) -> Option<f64> {
        let count: f64 = raw?.trim().parse().ok()?;
        (count.is_finite() && count > 0.0).then_some(count)
    }

    #[must_use]
    pub fn stamp(&self) -> Option<String> {
        self.build_time
            .map(|time| format!("{} {time}", self.version))
    }
}

/// Set when a release is built (`OVERBRIDGE_VERSION=v1.2.3 cargo build --release`), so a binary run outside Nix and its wrapper still has an identity.
const BAKED_VERSION: Option<&str> = option_env!("OVERBRIDGE_VERSION");
/// Seconds since epoch of the release's commit, set with `BAKED_VERSION`.
const BAKED_BUILD_TIME: Option<&str> = option_env!("OVERBRIDGE_BUILD_TIME");

/// The identity to send: the environment's pair when it names a version, else the pair baked in at build time, else `dev` with the
/// environment's build time.
///
/// A version and a build time always come from the same source, so two builds never mix.
#[must_use]
pub fn resolve_id(env_version: Option<&str>, env_time: Option<&str>) -> BuildId {
    pick_id(env_version, env_time, BAKED_VERSION, BAKED_BUILD_TIME)
}

fn named(value: Option<&str>) -> Option<&str> {
    value.filter(|text| !text.is_empty())
}

fn pick_id(
    env_version: Option<&str>,
    env_time: Option<&str>,
    baked_version: Option<&str>,
    baked_time: Option<&str>,
) -> BuildId {
    if let Some(version) = named(env_version) {
        return BuildId {
            version: version.to_owned(),
            build_time: BuildId::parse_time(env_time),
        };
    }
    if let Some(version) = named(baked_version) {
        return BuildId {
            version: version.to_owned(),
            build_time: BuildId::parse_time(baked_time),
        };
    }

    BuildId {
        version: "dev".to_owned(),
        build_time: BuildId::parse_time(env_time),
    }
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
pub fn is_newer_release(candidate: &str, current: &str) -> bool {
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
    #[case(
        Some("3870b2a"),
        Some("1763200000"),
        None,
        None, ("3870b2a", Some(1_763_200_000.0)))]
    #[case(
        Some("3870b2a"),
        None,
        Some("v1.2.3"),
        Some("1700000000"), ("3870b2a", None))]
    #[case(
        Some(""),
        Some("1763200000"),
        Some("v1.2.3"),
        Some("1700000000"), ("v1.2.3", Some(1_700_000_000.0)))]
    #[case(
        None,
        None,
        Some("v1.2.3"),
        Some("1700000000"), ("v1.2.3", Some(1_700_000_000.0)))]
    #[case(None, None, Some("v1.2.3"), None, ("v1.2.3", None))]
    #[case(None, Some("1763200000"), None, None, ("dev", Some(1_763_200_000.0)))]
    #[case(None, None, Some(""), Some("1700000000"), ("dev", None))]
    #[case(None, None, None, None, ("dev", None))]
    fn an_identity_never_mixes_sources(
        #[case] env_version: Option<&str>,
        #[case] env_time: Option<&str>,
        #[case] baked_version: Option<&str>,
        #[case] baked_time: Option<&str>,
        #[case] want: (&str, Option<f64>),
    ) {
        assert_eq!(
            pick_id(env_version, env_time, baked_version, baked_time),
            id(want.0, want.1)
        );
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
        assert_eq!(BuildId::parse_time(raw), want, "raw {raw:?}");
    }
}
