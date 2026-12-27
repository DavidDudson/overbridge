//! The handshake: who the server is, read before a long-lived client trusts it.

use serde_json::Value;

use ob_daemon_proto::handshake::{BuildId, PROTOCOL, Relation, relation};

/// What `GET /v1/hello` says of the server.
#[derive(Debug, Clone, PartialEq)]
pub struct Hello {
    pub id: BuildId,
    pub protocol: u32,
    pub pid: Option<u32>,
    pub started_at_ms: Option<u64>,
    pub exe: Option<String>,
    pub exe_replaced: bool,
}

impl Hello {
    /// Read a hello body; none when it has no version.
    #[must_use]
    pub fn parse(body: &str) -> Option<Self> {
        let value: Value = serde_json::from_str(body).ok()?;
        let version = value
            .get("version")?
            .as_str()
            .filter(|text| !text.is_empty())?;
        Some(Self {
            id: BuildId {
                version: version.to_owned(),
                build_time: value.get("buildTime").and_then(Value::as_f64),
            },
            protocol: value
                .get("protocol")
                .and_then(Value::as_u64)
                .and_then(|num| u32::try_from(num).ok())
                .unwrap_or(0),
            pid: value
                .get("pid")
                .and_then(Value::as_u64)
                .and_then(|num| u32::try_from(num).ok()),
            started_at_ms: value.get("startedAtMs").and_then(Value::as_u64),
            exe: value.get("exe").and_then(Value::as_str).map(str::to_owned),
            exe_replaced: value
                .get("exeReplaced")
                .and_then(Value::as_bool)
                .unwrap_or(false),
        })
    }
}

/// How this client stands to the server it reached.
#[derive(Debug, Clone, PartialEq)]
pub enum Handshake {
    /// Nothing answered, or the server predates the handshake and answered no hello.
    NoHello,
    /// Same build and protocol: talk.
    Match(Hello),
    /// The server is older: replace it.
    Replace(Hello),
    /// The server is newer: refuse; this process is the stale one.
    Refuse(Hello),
    /// Another build neither side may replace, or another protocol: refuse, leave the server alone.
    Mismatch(Hello),
}

impl Handshake {
    /// Judge a hello against this client's own build.
    #[must_use]
    pub fn judge(client: &BuildId, hello: Hello) -> Self {
        match relation(client, &hello.id) {
            Relation::Same if hello.protocol == PROTOCOL => Self::Match(hello),
            Relation::Same | Relation::Other => Self::Mismatch(hello),
            Relation::ServerOlder => Self::Replace(hello),
            Relation::ServerNewer => Self::Refuse(hello),
        }
    }

    /// The line to print when this client must not talk to the server, none when it may (or there is nothing to refuse).
    #[must_use]
    pub fn refusal(&self, client: &BuildId) -> Option<String> {
        match self {
            Self::Refuse(hello) => Some(format!(
                "this process is {} but the running server is {}: it is stale. Restart it (for ob mcp, restart the agent session)",
                client.version, hello.id.version
            )),
            Self::Mismatch(hello) => Some(format!(
                "this process is {} (protocol {PROTOCOL}) and the running server is {} (protocol {}): They cannot talk. Run the same build of both",
                client.version, hello.id.version, hello.protocol
            )),
            Self::NoHello | Self::Match(_) | Self::Replace(_) => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    fn id(version: &str) -> BuildId {
        BuildId {
            version: version.to_owned(),
            build_time: None,
        }
    }

    fn hello(version: &str, protocol: u32) -> Hello {
        Hello {
            id: id(version),
            protocol,
            pid: Some(7),
            started_at_ms: Some(1),
            exe: Some("/bin/obd".to_owned()),
            exe_replaced: false,
        }
    }

    #[rstest]
    #[case("v2.2.0", "v2.2.0", 1, "match")]
    #[case("v2.2.0", "v2.1.1", 1, "replace")]
    #[case("v2.1.1", "v2.2.0", 1, "refuse")]
    #[case("dev", "v2.2.0", 1, "mismatch")]
    #[case("v2.2.0", "v2.2.0", 2, "mismatch")]
    fn judges_a_server(
        #[case] client: &str,
        #[case] server: &str,
        #[case] protocol: u32,
        #[case] want: &str,
    ) {
        let got = match Handshake::judge(&id(client), hello(server, protocol)) {
            Handshake::Match(_) => "match",
            Handshake::Replace(_) => "replace",
            Handshake::Refuse(_) => "refuse",
            Handshake::Mismatch(_) => "mismatch",
            Handshake::NoHello => "none",
        };
        assert_eq!(got, want);
    }

    #[test]
    fn a_newer_server_makes_a_clear_refusal() {
        let verdict = Handshake::judge(&id("v2.1.1"), hello("v2.2.0", 1));
        assert_eq!(
            verdict.refusal(&id("v2.1.1")).as_deref(),
            Some(
                "this process is v2.1.1 but the running server is v2.2.0: it is stale. Restart it (for ob mcp, restart the agent session)"
            )
        );
    }

    #[test]
    fn parses_a_hello_body() {
        let body = r#"{"version":"v2.2.0","buildTime":5.0,"protocol":1,"pid":9,"startedAtMs":3,"exe":"/x/obd","exeReplaced":true}"#;
        assert_eq!(
            Hello::parse(body),
            Some(Hello {
                id: BuildId {
                    version: "v2.2.0".to_owned(),
                    build_time: Some(5.0)
                },
                protocol: 1,
                pid: Some(9),
                started_at_ms: Some(3),
                exe: Some("/x/obd".to_owned()),
                exe_replaced: true,
            })
        );
        assert_eq!(Hello::parse(r#"{"pid":1}"#), None);
        assert_eq!(Hello::parse("nope"), None);
    }
}
