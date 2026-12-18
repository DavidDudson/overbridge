//! `comment_patches` against the diffs the TypeScript `commentPatch` made for the same sources (recorded in `golden/patches.json`).

use ob_recommend::{PatchError, comment_patches};
use serde_json::{Value, json};

const GOLDEN: &str = include_str!("golden/patches.json");

fn text(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

#[test]
fn patches_equal_the_typescript_diffs() {
    let cases: Vec<Value> = serde_json::from_str(GOLDEN).expect("golden parses");

    assert_eq!(cases.len(), 6);

    for case in &cases {
        let dir = tempfile::tempdir().expect("tempdir");
        let proposals = dir.path().join("p.json");
        let file = text(case, "file");
        let source = text(case, "source");
        let row = json!([{
            "file": file,
            "line": case.get("line"),
            "text": text(case, "text"),
            "why": "because",
        }]);

        std::fs::write(&proposals, row.to_string()).expect("write");

        let got = comment_patches(&proposals, &|name| (name == file).then(|| source.clone()))
            .expect("patches");

        assert_eq!(got.patches.len(), 1, "{}", text(case, "name"));
        assert_eq!(
            got.patches.first().map(|patch| patch.diff.as_str()),
            Some(text(case, "diff").as_str()),
            "{}",
            text(case, "name")
        );
    }
}

#[test]
fn a_missing_source_and_unusable_rows_are_refused() {
    let dir = tempfile::tempdir().expect("tempdir");
    let proposals = dir.path().join("p.json");

    std::fs::write(
        &proposals,
        json!([{"file": "a.ts", "line": 1, "text": "ok", "why": "w"}]).to_string(),
    )
    .expect("write");

    assert_eq!(
        comment_patches(&proposals, &|_| None),
        Err(PatchError::Failed("a.ts: no such file".to_owned()))
    );

    std::fs::write(
        &proposals,
        json!([{"file": "a.ts", "line": 0, "text": "ok", "why": "w"}]).to_string(),
    )
    .expect("write");

    assert!(matches!(
        comment_patches(&proposals, &|_| Some("x\n".to_owned())),
        Err(PatchError::Unusable(_))
    ));
}
