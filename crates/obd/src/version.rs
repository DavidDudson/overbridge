//! Build identity and who may replace whom.

/// The identity a client and the server compare.
#[derive(Debug, Clone, PartialEq)]
pub struct BuildId {
    pub version: String,
    /// Seconds since epoch; absent on a build without one (a dev checkout).
    pub build_time: Option<f64>,
}

/// Set when a release is built (`OVERBRIDGE_VERSION=v1.2.3 cargo build --release`), so a binary run outside Nix and its wrapper still has an identity.
const BAKED_VERSION: Option<&str> = option_env!("OVERBRIDGE_VERSION");
/// Seconds since epoch of the release's commit, set with `BAKED_VERSION`.
const BAKED_BUILD_TIME: Option<&str> = option_env!("OVERBRIDGE_BUILD_TIME");

/// The identity to send: the environment's pair when it names a version, else the pair baked in at build time, else `dev` with the
/// environment's build time.
///
/// A version and a build time always come from the same source, so two builds never mix. The TS server also reads `package.json`; a daemon has none.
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
            build_time: parse_build_time(env_time),
        };
    }
    if let Some(version) = named(baked_version) {
        return BuildId {
            version: version.to_owned(),
            build_time: parse_build_time(baked_time),
        };
    }

    BuildId {
        version: "dev".to_owned(),
        build_time: parse_build_time(env_time),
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

/// The wire protocol of the handshake and of the routes it gates. Bump it when a route's shape changes.
pub const PROTOCOL: u32 = 1;

/// How a client's build stands to the server it reached.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Relation {
    /// Same version and build: talk.
    Same,
    /// The server is older than the client: the client replaces it.
    ServerOlder,
    /// The server is newer than the client: the client refuses and says to restart it.
    ServerNewer,
    /// Neither is newer (a rev or `dev` against a release): the client refuses and leaves the server alone.
    Other,
}

/// Compare a client to a server by the one ordering `should_replace` uses, so a pair is never older and newer at once.
#[must_use]
pub fn relation(client: &BuildId, server: &BuildId) -> Relation {
    let same_time = match (client.build_time, server.build_time) {
        (Some(left), Some(right)) => (left - right).abs() < f64::EPSILON,
        _ => true,
    };
    if client.version == server.version && same_time {
        Relation::Same
    } else if should_replace(client, server) {
        Relation::ServerOlder
    } else if should_replace(server, client) {
        Relation::ServerNewer
    } else {
        Relation::Other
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

/// The line every start leaves in the log: which build is serving.
pub(crate) fn log_start(id: &BuildId, pid: u32) {
    tracing::info!(
        version = %id.version,
        build_time = ?id.build_time,
        protocol = PROTOCOL,
        pid,
        "obd starting"
    );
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
    #[case(id("v2.2.0", Some(5.0)), id("v2.2.0", Some(5.0)), Relation::Same)]
    #[case(id("v2.2.0", Some(5.0)), id("v2.2.0", None), Relation::Same)]
    #[case(
        id("v2.2.0", Some(6.0)),
        id("v2.1.1", Some(5.0)),
        Relation::ServerOlder
    )]
    #[case(
        id("v2.1.1", Some(5.0)),
        id("v2.2.0", Some(6.0)),
        Relation::ServerNewer
    )]
    #[case(id("v2.2.0", None), id("v2.1.1", None), Relation::ServerOlder)]
    #[case(id("v2.1.1", None), id("v2.2.0", None), Relation::ServerNewer)]
    #[case(id("dev", None), id("v2.2.0", None), Relation::Other)]
    #[case(id("v2.2.0", None), id("3870b2a", None), Relation::Other)]
    #[case(
        id("v2.2.0", Some(5.0)),
        id("v2.2.0", Some(6.0)),
        Relation::ServerNewer
    )]
    fn relates_a_client_to_a_server(
        #[case] client: BuildId,
        #[case] server: BuildId,
        #[case] want: Relation,
    ) {
        assert_eq!(relation(&client, &server), want, "{client:?} vs {server:?}");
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
