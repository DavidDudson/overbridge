//! The end of a running command's output.
//!
//! The stream carries none of it; Claude Code writes it to
//! `<tmp>/claude-<uid>/<folder>/<session>/tasks/<task>.output`, a layout it does not document, so a
//! file that is not there only hides the tail.

use std::fs::File;
use std::io::{Read as _, Seek as _, SeekFrom};
use std::path::{Path, PathBuf};

const LINES: usize = 12;
const BYTES: u64 = 4096;

/// Ids come from the agent, so one that could leave its folder is refused.
fn plain(id: &str) -> bool {
    !id.is_empty()
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

/// The output file of `task` under the agent's temporary folder.
#[must_use]
pub fn output_file(tmp: &Path, uid: u32, session: &str, task: &str) -> Option<PathBuf> {
    if !plain(session) || !plain(task) {
        return None;
    }

    std::fs::read_dir(tmp.join(format!("claude-{uid}")))
        .ok()?
        .filter_map(Result::ok)
        .map(|folder| {
            folder
                .path()
                .join(session)
                .join("tasks")
                .join(format!("{task}.output"))
        })
        // a link could point anywhere
        .find(|path| path.symlink_metadata().is_ok_and(|found| found.is_file()))
}

/// The last lines of `path` as a terminal would leave them, without colours or control characters.
#[must_use]
pub fn tail(path: &Path) -> Option<String> {
    let mut file = File::open(path).ok()?;
    let from = file.metadata().ok()?.len().saturating_sub(BYTES);
    file.seek(SeekFrom::Start(from)).ok()?;
    let mut bytes = Vec::new();
    file.take(BYTES).read_to_end(&mut bytes).ok()?;
    let text = ob_termtext::strip_ansi(&String::from_utf8_lossy(&bytes));
    let mut lines: Vec<String> = text
        .lines()
        .rev()
        .take(LINES)
        .map(|line| {
            // a carriage return draws over what was there
            let drawn = line.trim_end_matches('\r').rsplit('\r').next();
            drawn
                .unwrap_or_default()
                .chars()
                .filter(|ch| *ch == '\t' || !ch.is_control())
                .collect()
        })
        .collect();
    lines.reverse();

    (!lines.is_empty()).then(|| lines.join("\n"))
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    #[rstest]
    #[case::found("s1", "k1", true)]
    #[case::other_task("s1", "k2", false)]
    #[case::leaves_the_folder("..", "k1", false)]
    fn an_output_file_is_found_by_session_and_task(
        #[case] session: &str,
        #[case] task: &str,
        #[case] found: bool,
    ) {
        let tmp = tempfile::tempdir().expect("tmp");
        let tasks = tmp.path().join("claude-7/-w/s1/tasks");
        std::fs::create_dir_all(&tasks).expect("dirs");
        std::fs::write(tasks.join("k1.output"), "x").expect("write");

        let got = output_file(tmp.path(), 7, session, task);

        assert_eq!(got.is_some(), found);
    }

    #[test]
    fn a_tail_is_the_last_twelve_lines_as_a_terminal_leaves_them() {
        let tmp = tempfile::tempdir().expect("tmp");
        let path = tmp.path().join("out");
        let text = (1..=14)
            .map(|line| format!("\u{7}old\r\u{1b}[32m{line}\u{1b}[0m\r\n"))
            .collect::<Vec<_>>()
            .concat();
        std::fs::write(&path, text).expect("write");

        let got = tail(&path);

        assert_eq!(
            got.as_deref(),
            Some("3\n4\n5\n6\n7\n8\n9\n10\n11\n12\n13\n14")
        );
    }
}
