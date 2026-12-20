//! The held review feedback of a review environment (`<meta>/review-held/<ws>.json`), as `src/review-held.ts` reads and writes it.

use std::path::{Path, PathBuf};

use ob_prs_cmd::Held;
use serde_json::Value;

fn path_of(meta: &Path, ws: &str) -> PathBuf {
    meta.join("review-held").join(format!("{ws}.json"))
}

/// The held feedback of `ws`; findings of an unknown tier are dropped. None when there is no readable held review.
pub(crate) fn read(meta: &Path, ws: &str) -> Option<Held> {
    let mut file: Value =
        serde_json::from_str(&std::fs::read_to_string(path_of(meta, ws)).ok()?).ok()?;
    let findings = file.get_mut("findings")?.as_array_mut()?;

    findings.retain(|found| {
        found
            .get("severity")
            .and_then(Value::as_str)
            .is_some_and(|tier| ["change-requested", "nit", "future"].contains(&tier))
    });

    let held: Held = serde_json::from_value(file).ok()?;

    (!held.slug.is_empty() && held.pr != 0).then_some(held)
}

/// Replace the held file, atomically and readable by the user only: two-space JSON and a newline.
pub(crate) fn write(meta: &Path, ws: &str, held: &Held) -> bool {
    let Ok(body) = serde_json::to_string_pretty(held) else {
        return false;
    };

    std::fs::create_dir_all(meta.join("review-held")).is_ok()
        && ob_fs::write_atomic_mode(&path_of(meta, ws), format!("{body}\n").as_bytes(), 0o600)
            .is_ok()
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::{read, write};

    const FILE: &str = r#"{
  "slug": "o/r",
  "pr": 7,
  "head": "abc",
  "at": "2026-01-01T00:00:00Z",
  "summary": "ok",
  "findings": [
    {"id": 1, "severity": "nit", "persona": "p", "file": "a.rs", "line": 3, "summary": "s", "detail": "", "suggestion": "", "keep": true},
    {"id": 2, "severity": "weird", "persona": "p", "file": "a.rs", "line": 4, "summary": "s", "detail": "", "suggestion": "", "keep": true}
  ]
}
"#;

    #[test]
    fn a_held_file_keeps_its_known_tiers_and_writes_back_as_typescript_does() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let meta = dir.path();

        std::fs::create_dir_all(meta.join("review-held")).expect("the folder");
        std::fs::write(meta.join("review-held/ws.json"), FILE).expect("the file");

        let held = read(meta, "ws").expect("a held review");

        assert_eq!(held.findings.len(), 1);
        assert!(write(meta, "ws", &held));
        assert_eq!(
            std::fs::read_to_string(meta.join("review-held/ws.json")).expect("the file"),
            FILE.replace(
                ",\n    {\"id\": 2, \"severity\": \"weird\", \"persona\": \"p\", \"file\": \"a.rs\", \"line\": 4, \"summary\": \"s\", \"detail\": \"\", \"suggestion\": \"\", \"keep\": true}",
                ""
            )
            .replace(
                "{\"id\": 1, \"severity\": \"nit\", \"persona\": \"p\", \"file\": \"a.rs\", \"line\": 3, \"summary\": \"s\", \"detail\": \"\", \"suggestion\": \"\", \"keep\": true}",
                "{\n      \"id\": 1,\n      \"severity\": \"nit\",\n      \"persona\": \"p\",\n      \"file\": \"a.rs\",\n      \"line\": 3,\n      \"summary\": \"s\",\n      \"detail\": \"\",\n      \"suggestion\": \"\",\n      \"keep\": true\n    }"
            )
        );
    }
}
