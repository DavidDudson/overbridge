//! How a client's build stands to the daemon's.

pub use ob_proto::identity::{BuildId, resolve_id, should_replace};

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

}
