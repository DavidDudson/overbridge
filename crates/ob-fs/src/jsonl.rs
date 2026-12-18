//! One record per line files: appended in a single write, read back skipping what is not JSON.

use std::fs::{self, File, OpenOptions};
use std::io::{BufRead as _, BufReader, ErrorKind};
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::Path;

use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::error::FsError;

/// Append `records` to `path` as one JSON line each, making the file (mode 0600) and its folder if needed.
///
/// The whole batch goes out in one `write` on an `O_APPEND` handle, as `appendFileSync` does, so lines from
/// concurrent writers in either language never interleave inside a line.
///
/// # Errors
///
/// [`FsError::Json`] when a record cannot be serialized; [`FsError::Io`] when the folder or file cannot be created or written.
pub fn append<T: Serialize>(path: &Path, records: &[T]) -> Result<(), FsError> {
    let mut batch = Vec::new();
    for record in records {
        serde_json::to_writer(&mut batch, record).map_err(|source| FsError::Json {
            path: path.to_path_buf(),
            source,
        })?;
        batch.push(b'\n');
    }
    let open = || {
        OpenOptions::new()
            .append(true)
            .create(true)
            .mode(0o600)
            .open(path)
    };
    let mut file = match open() {
        Err(err) if err.kind() == ErrorKind::NotFound => {
            if let Some(dir) = path.parent() {
                fs::create_dir_all(dir).map_err(FsError::io(dir))?;
            }
            open()
        }
        other => other,
    }
    .map_err(FsError::io(path))?;
    std::io::Write::write_all(&mut file, &batch).map_err(FsError::io(path))
}

/// The records of `path`, oldest first. A missing file has none; a line that is not JSON of type `T` (a torn
/// write, bad UTF-8, a blank line) is skipped, as the TypeScript stores skip it.
///
/// # Errors
///
/// [`FsError::Io`] when the file exists but cannot be opened.
pub fn read<T: DeserializeOwned>(path: &Path) -> Result<impl Iterator<Item = T>, FsError> {
    let reader = match File::open(path) {
        Ok(file) => Some(BufReader::new(file)),
        Err(err) if err.kind() == ErrorKind::NotFound => None,
        Err(err) => return Err(FsError::io(path)(err)),
    };
    Ok(reader
        .into_iter()
        .flat_map(|raw| raw.split(b'\n'))
        .map_while(Result::ok)
        .filter_map(|line| serde_json::from_slice(&line).ok()))
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt as _;
    use std::thread;

    use pretty_assertions::assert_eq;
    use serde_json::{Value, json};

    use super::*;

    fn dir() -> tempfile::TempDir {
        tempfile::tempdir().unwrap()
    }

    #[test]
    fn a_batch_is_one_line_per_record_and_appends_accumulate() {
        let root = dir();
        let path = root.path().join("sub").join("h.jsonl");
        append(&path, &[json!({"a": 1}), json!({"a": 2})]).unwrap();
        append(&path, &[json!("x")]).unwrap();
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "{\"a\":1}\n{\"a\":2}\n\"x\"\n"
        );
    }

    #[test]
    fn a_new_file_is_private() {
        let root = dir();
        let path = root.path().join("h.jsonl");
        append(&path, &[json!(1)]).unwrap();
        let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }

    #[test]
    fn read_skips_torn_blank_and_non_utf8_lines_in_order() {
        let root = dir();
        let path = root.path().join("h.jsonl");
        let mut bytes = b"{\"n\":1}\n\nnot json\n".to_vec();
        bytes.extend_from_slice(b"{\"n\":\xff}\n");
        bytes.extend_from_slice(b"{\"n\":2}\n{\"n\":3");
        fs::write(&path, bytes).unwrap();
        let got: Vec<Value> = read(&path).unwrap().collect();
        assert_eq!(got, vec![json!({"n": 1}), json!({"n": 2})]);
    }

    #[test]
    fn a_path_that_opens_but_cannot_be_read_ends_instead_of_spinning() {
        let root = dir();
        assert_eq!(read::<Value>(root.path()).unwrap().count(), 0);
    }

    #[test]
    fn a_missing_file_has_no_records() {
        let root = dir();
        assert_eq!(read::<Value>(&root.path().join("none")).unwrap().count(), 0);
    }

    /// One writer's 500 padded records.
    fn append_burst(path: &Path, writer: u32) {
        for seq in 0..500_u32 {
            append(
                path,
                &[json!({"w": writer, "i": seq, "pad": "x".repeat(200)})],
            )
            .unwrap();
        }
    }

    #[test]
    fn concurrent_appenders_lose_and_tear_nothing() {
        let root = dir();
        let path = root.path().join("h.jsonl");
        thread::scope(|scope| {
            for writer in 0..4_u32 {
                let shared = &path;
                scope.spawn(move || append_burst(shared, writer));
            }
        });
        let mut seen: Vec<(u64, u64)> = read::<Value>(&path)
            .unwrap()
            .map(|record| (record["w"].as_u64().unwrap(), record["i"].as_u64().unwrap()))
            .collect();
        seen.sort_unstable();
        let want: Vec<(u64, u64)> = (0..4)
            .flat_map(|writer| (0..500).map(move |seq| (writer, seq)))
            .collect();
        assert_eq!(seen, want);
    }
}
