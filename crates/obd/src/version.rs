//! Build identity and who may replace whom.

pub use ob_proto::identity::{BuildId, resolve_id};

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
