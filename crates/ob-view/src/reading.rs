use std::path::Path;

use ob_proto::gui::ReviewProgress;
use serde::Deserialize;

#[derive(Deserialize)]
struct Record {
    dir: std::path::PathBuf,
    expected: Vec<String>,
}

pub(crate) fn progress(meta: &Path, ws: &str) -> Option<ReviewProgress> {
    let raw = std::fs::read(meta.join("review-progress").join(format!("{ws}.json"))).ok()?;
    let record: Record = serde_json::from_slice(&raw).ok()?;
    let done = record
        .expected
        .iter()
        .filter(|name| {
            std::fs::metadata(record.dir.join(format!("{name}.json")))
                .is_ok_and(|file| file.len() > 0)
        })
        .count();

    Some(ReviewProgress {
        done: u64::try_from(done).ok()?,
        total: u64::try_from(record.expected.len()).ok()?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_the_reviewers_that_wrote_their_output() {
        let meta = tempfile::tempdir().expect("meta");
        let dir = meta.path().join("scratch");
        std::fs::create_dir_all(meta.path().join("review-progress")).expect("folder");
        std::fs::create_dir_all(&dir).expect("scratch");
        std::fs::write(dir.join("security.json"), "{}").expect("done");
        std::fs::write(dir.join("docs.json"), "").expect("empty");
        std::fs::write(
            meta.path().join("review-progress/ws.json"),
            serde_json::json!({"dir": dir, "expected": ["security", "docs", "tests"]}).to_string(),
        )
        .expect("record");

        assert_eq!(
            progress(meta.path(), "ws"),
            Some(ReviewProgress { done: 1, total: 3 })
        );
        assert_eq!(progress(meta.path(), "other"), None);
    }
}
