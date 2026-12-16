//! The committed corpus (`proto/fixtures/shellview/corpus.jsonl`, recorded from the TypeScript implementation by
//! `tools/shellview-corpus.ts`) replays to the same records.

use ob_shellview::corpus::replay;
use serde_json::Value;

#[test]
fn replays_the_typescript_corpus() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../proto/fixtures/shellview/corpus.jsonl"
    );
    let text = std::fs::read_to_string(path).expect("corpus is committed");
    let mut cases = 0;
    let mut differing = 0;
    let mut mismatches = Vec::new();

    for line in text.lines().filter(|line| !line.is_empty()) {
        let expected: Value = serde_json::from_str(line).expect("each line is JSON");
        let got = replay(&expected);

        cases += 1;

        if got != expected {
            differing += 1;

            if mismatches.len() < 5 {
                mismatches.push(format!("expected {expected}\n     got {got}"));
            }
        }
    }

    assert!(cases > 1000, "corpus has {cases} cases");
    assert!(
        mismatches.is_empty(),
        "{differing} of {cases} cases differ, first 5:\n{}",
        mismatches.join("\n")
    );
}
