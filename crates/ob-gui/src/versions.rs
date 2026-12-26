//! What the status bar says of the builds running, from `/view/components` and the window's own build.

use jiff::Timestamp;
use jiff::tz::TimeZone;
use ob_proto::gui::{Component, Components};
use ob_proto::identity::BuildId;

use crate::status_bar::spelled;

pub(crate) fn connected_label(found: Option<&Components>) -> String {
    found
        .and_then(|found| found.server.version.as_deref())
        .map_or_else(
            || "Connected".to_owned(),
            |version| format!("Connected {version}"),
        )
}

/// One line per process; a build unlike the server's says so in words.
pub(crate) fn tip(found: &Components, gui: &BuildId, now_ms: u64, zone: &TimeZone) -> String {
    let server = &found.server;
    let gui = Component {
        name: "GUI".to_owned(),
        version: Some(gui.version.clone()),
        build_time: gui.build_time.map(Into::into),
        started_at_ms: None,
    };
    let up = server.started_at_ms.map(|at| {
        let age = std::time::Duration::from_millis(now_ms.saturating_sub(at));
        format!("up {}", spelled(age))
    });
    let own = [Some(line(server, server, zone)), up]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join("  ");
    let mcp = found
        .mcp
        .iter()
        .map(|row| format!("  {}", line(row, server, zone)));
    let (same, other): (Vec<_>, Vec<_>) = found
        .holders
        .iter()
        .partition(|row| row.version.is_some() && !differs(row, server));
    let holders = (!found.holders.is_empty()).then(|| match (same.len(), &server.version) {
        (0, _) | (_, None) => "Holders".to_owned(),
        (count, Some(version)) => format!("Holders  {count} on {version}"),
    });

    [own, line(&gui, server, zone)]
        .into_iter()
        .chain((!found.mcp.is_empty()).then(|| "MCP".to_owned()))
        .chain(mcp)
        .chain(holders)
        .chain(
            other
                .into_iter()
                .map(|row| format!("  {}", line(row, server, zone))),
        )
        .collect::<Vec<_>>()
        .join("\n")
}

/// A missing build time (a dev checkout) is no difference.
fn differs(row: &Component, server: &Component) -> bool {
    row.version != server.version
        || matches!((row.build_time, server.build_time), (Some(one), Some(two)) if one != two)
}

fn line(row: &Component, server: &Component, zone: &TimeZone) -> String {
    let Some(version) = row.version.as_deref() else {
        return format!("{}  unknown", row.name);
    };
    let built = row
        .build_time
        .and_then(|time| built(time.get(), zone))
        .map(|at| format!("  built {at}"))
        .unwrap_or_default();
    let mark = if differs(row, server) {
        "  differs"
    } else {
        ""
    };

    format!("{}  {version}{built}{mark}", row.name)
}

#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "epoch seconds are far below 2^53"
)]
fn built(seconds: f64, zone: &TimeZone) -> Option<String> {
    let at = Timestamp::from_second(seconds as i64).ok()?;

    Some(
        at.to_zoned_datetime(zone.clone())
            .strftime("%-d %b %H:%M")
            .to_string(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(name: &str, version: Option<&str>, build_time: Option<f64>) -> Component {
        Component {
            name: name.to_owned(),
            version: version.map(str::to_owned),
            build_time: build_time.map(Into::into),
            started_at_ms: None,
        }
    }

    #[test]
    fn each_process_is_listed_and_other_builds_are_marked() {
        let found = Components {
            server: Component {
                started_at_ms: Some(0),
                ..row("obd", Some("v2"), Some(60.0))
            },
            mcp: vec![row("ws1", Some("v1"), None), row("ws2", None, None)],
            holders: vec![
                row("agent-ws1", Some("v2"), Some(60.0)),
                row("agent-ws2", Some("v2"), Some(0.0)),
            ],
        };
        let gui = BuildId {
            version: "v2".to_owned(),
            build_time: Some(60.0),
        };

        assert_eq!(connected_label(Some(&found)), "Connected v2");
        assert_eq!(connected_label(None), "Connected");
        assert_eq!(
            tip(&found, &gui, 120_000, &TimeZone::UTC),
            "obd  v2  built 1 Jan 00:01  up 2m\n\
             GUI  v2  built 1 Jan 00:01\n\
             MCP\n  ws1  v1  differs\n  ws2  unknown\n\
             Holders  1 on v2\n  agent-ws2  v2  built 1 Jan 00:00  differs"
        );
    }
}
