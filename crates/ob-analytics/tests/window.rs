use ob_analytics::{Source, Store};
use pretty_assertions::assert_eq;

#[test]
fn a_window_reads_its_rows_the_stages_before_it_and_the_oldest() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("a.jsonl");
    std::fs::write(
        &log,
        r#"{"kind":"claude","at":1000,"n":"oldest"}
{"kind":"claude","at":2000,"n":"dropped"}
{"kind":"stage","at":3000,"stage":"plan"}
{"kind":"removed","at":3200}
{"kind":"claude","at":3500,"event":"UserPromptSubmit"}
{"kind":"claude","at":4000,"event":"Stop"}
{"kind":"claude","at":9000,"n":"inside"}
"#,
    )
    .unwrap();
    let db = dir.path().join("analytics.db");
    let mut store = Store::open(&db).unwrap();
    let source = Source::Lines {
        dir: "history",
        ws: "a".to_owned(),
    };
    store.ingest(&source, &log).unwrap();

    let read = Store::reader(&db)
        .unwrap()
        .window("history", "a", 5000)
        .unwrap();

    assert_eq!(
        String::from_utf8(read).unwrap(),
        r#"{"kind":"claude","at":1000,"n":"oldest"}
{"kind":"stage","at":3000,"stage":"plan"}
{"kind":"removed","at":3200}
{"kind":"claude","at":3500,"event":"UserPromptSubmit"}
{"kind":"claude","at":4000,"event":"Stop"}
{"kind":"claude","at":9000,"n":"inside"}
"#
    );
}
