//! Build identity and who may replace whom.

#[cfg(test)]
use ob_proto::identity::is_newer_release;

pub use ob_daemon_proto::handshake::{
    BuildId, PROTOCOL, Relation, relation, resolve_id, should_replace,
};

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
