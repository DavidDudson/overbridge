use ob_proto::gui::{Component, Figure};
use std::os::unix::net::UnixListener;

use ob_view::read::components;
use pretty_assertions::assert_eq;

fn row(name: &str, version: Option<&str>, build_time: Option<f64>) -> Component {
    Component {
        name: name.to_owned(),
        version: version.map(str::to_owned),
        build_time: build_time.map(Figure::from),
        started_at_ms: None,
    }
}

#[test]
fn live_records_are_listed_and_a_build_without_one_is_unknown() {
    let meta = tempfile::tempdir().unwrap();
    let put = |path: &str, text: &str| {
        let path = meta.path().join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    };
    put("agent/b.mcp", r#"{"pid":1,"version":"v2","buildTime":7}"#);
    put("agent/a.mcp", r#"{"pid":1}"#);
    put("agent/gone.mcp", r#"{"pid":9,"version":"v1"}"#);
    put("holders/h1.id", "agent-b");
    put("holders/h1.ver", r#"{"pid":1,"version":"v1"}"#);
    put("holders/h2.id", "agent-a");
    let _listening = UnixListener::bind(meta.path().join("holders/h2.sock")).unwrap();
    put("holders/h3.id", "agent-dead");
    put("holders/h3.ver", r#"{"pid":9,"version":"v1"}"#);
    put("holders/h4.id", "agent-starting");
    put("holders/h5.id", "agent-killed");
    drop(UnixListener::bind(meta.path().join("holders/h5.sock")).unwrap());

    let found = components(meta.path(), row("obd", Some("v2"), None), &|pid| pid == 1);

    assert_eq!(found.server, row("obd", Some("v2"), None));
    assert_eq!(
        found.mcp,
        [row("a", None, None), row("b", Some("v2"), Some(7.0))]
    );
    assert_eq!(
        found.holders,
        [row("agent-a", None, None), row("agent-b", Some("v1"), None)]
    );
}
