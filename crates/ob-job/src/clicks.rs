//! The GUI's click log, which obd ingests.

use std::io;
use std::path::{Path, PathBuf};

use ob_proto::clicks::ClickRecord;

/// Past this the older half of the click rows is dropped.
const CLICKS_MAX_BYTES: u64 = 4 * 1024 * 1024;

#[must_use]
pub fn path(meta: &Path) -> PathBuf {
    meta.join("clicks").join("clicks.jsonl")
}

/// # Errors
/// As [`crate::append`].
pub fn append(meta: &Path, record: &ClickRecord) -> io::Result<()> {
    let mut line = serde_json::to_string(record)?;
    line.push('\n');
    crate::append_lines(&path(meta), &line, CLICKS_MAX_BYTES)
}

#[cfg(test)]
mod tests {
    use ob_proto::clicks::ClickInput;
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn a_click_is_one_line_in_the_clicks_file() {
        let meta = tempfile::tempdir().expect("a temp dir");
        let record = ClickRecord {
            at: 9,
            id: "work.refresh".to_owned(),
            screen: "work".to_owned(),
            input: ClickInput::Keyboard,
            extra: serde_json::Map::new(),
        };

        append(meta.path(), &record).expect("appends");

        assert_eq!(
            std::fs::read_to_string(path(meta.path())).expect("reads"),
            "{\"at\":9,\"id\":\"work.refresh\",\"screen\":\"work\",\"input\":\"keyboard\"}\n"
        );
    }
}
