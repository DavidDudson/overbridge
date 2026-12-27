//! Running `git`: one bounded call, with its stdin and the stderr of a failure.

use std::io::{Read, Write as _};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use crate::error::Failure;

/// A test can put a fake behind it.
pub trait Git: Send + Sync {
    /// # Errors
    /// Git failed (the error carries its stderr), could not start, or ran past the time limit.
    fn run(&self, dir: &Path, args: &[&str], input: &str) -> Result<String, Failure>;

    /// [`Self::run`] with `index` in place of the repo's own.
    ///
    /// # Errors
    /// As [`Self::run`], and when this runner cannot swap the index.
    fn run_indexed(
        &self,
        _dir: &Path,
        _index: &Path,
        _args: &[&str],
        _input: &str,
    ) -> Result<String, Failure> {
        Err(Failure::new("this git runner cannot swap the index"))
    }

    /// The text of each object in `ids`' order, `None` where there is no blob of that name.
    ///
    /// # Errors
    /// The read itself failed, so no answer says whether a blob is there.
    fn blobs(&self, dir: &Path, ids: &[&str]) -> Result<Vec<Option<String>>, Failure> {
        Ok(ids
            .iter()
            .map(|id| self.run(dir, &["cat-file", "blob", *id], "").ok())
            .collect())
    }
}

#[derive(Debug, Clone, Copy)]
pub struct SystemGit {
    timeout: Duration,
}

impl SystemGit {
    #[must_use]
    pub const fn new(timeout: Duration) -> Self {
        Self { timeout }
    }

    fn bytes(
        &self,
        dir: &Path,
        index: Option<&Path>,
        args: &[&str],
        input: &str,
    ) -> Result<Vec<u8>, Failure> {
        let mut child = Command::new("git")
            .args(args)
            .current_dir(dir)
            .envs(index.map(|path| ("GIT_INDEX_FILE", path)))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(Failure::from)?;
        let mut stdin = child.stdin.take().ok_or_else(|| Failure::new("no stdin"))?;
        let stdout = drain(
            child
                .stdout
                .take()
                .ok_or_else(|| Failure::new("no stdout"))?,
        );
        let stderr = drain(
            child
                .stderr
                .take()
                .ok_or_else(|| Failure::new("no stderr"))?,
        );
        let input = input.to_owned();
        // A git that exits before it reads its input closes the pipe: its status and stderr say why.
        thread::spawn(move || stdin.write_all(input.as_bytes()).unwrap_or_default());
        let Ok(out) = stdout.recv_timeout(self.timeout) else {
            child.kill().unwrap_or_default();
            child.wait().unwrap_or_default();
            return Err(Failure::new(format!(
                "git {} in {} timed out",
                args.join(" "),
                dir.display()
            )));
        };
        let errors = stderr.recv_timeout(self.timeout).unwrap_or_default();
        let status = child.wait().map_err(Failure::from)?;
        if status.success() {
            Ok(out)
        } else {
            Err(Failure::new(format!(
                "git {} failed: {}",
                args.join(" "),
                lossy(&errors).trim()
            )))
        }
    }
}

/// Drains on its own thread, so no pipe of the child fills while another is waited on.
fn drain<R: Read + Send + 'static>(mut source: R) -> mpsc::Receiver<Vec<u8>> {
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let mut bytes = Vec::new();
        source.read_to_end(&mut bytes).unwrap_or_default();
        sender.send(bytes).unwrap_or_default();
    });
    receiver
}

fn lossy(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// One answer of `cat-file --batch` and what follows it: `<oid> <type> <size>\n<bytes>\n`, or `<name> missing\n`.
fn batch_answer(out: &[u8]) -> Option<(Option<String>, &[u8])> {
    let end = out.iter().position(|byte| *byte == b'\n')?;
    let (header, rest) = out.split_at_checked(end)?;
    let rest = rest.get(1..)?;
    let mut words = header.split(|byte| *byte == b' ').skip(1);
    let (Some(kind), Some(size)) = (words.next(), words.next()) else {
        return Some((None, rest));
    };
    let size = std::str::from_utf8(size).ok()?.parse().ok()?;
    let (body, rest) = rest.split_at_checked(size)?;
    Some(((kind == b"blob").then(|| lossy(body)), rest.get(1..)?))
}

/// The answers to `count` names; a cut output leaves the rest `None`.
fn batch_answers(mut out: &[u8], count: usize) -> Vec<Option<String>> {
    std::iter::from_fn(|| {
        let (answer, rest) = batch_answer(out)?;
        out = rest;
        Some(answer)
    })
    .chain(std::iter::repeat(None))
    .take(count)
    .collect()
}

impl Git for SystemGit {
    fn run(&self, dir: &Path, args: &[&str], input: &str) -> Result<String, Failure> {
        self.bytes(dir, None, args, input).map(|out| lossy(&out))
    }

    fn run_indexed(
        &self,
        dir: &Path,
        index: &Path,
        args: &[&str],
        input: &str,
    ) -> Result<String, Failure> {
        self.bytes(dir, Some(index), args, input)
            .map(|out| lossy(&out))
    }

    fn blobs(&self, dir: &Path, ids: &[&str]) -> Result<Vec<Option<String>>, Failure> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let names: String = ids.iter().flat_map(|id| [*id, "\n"]).collect();
        let out = self.bytes(dir, None, &["cat-file", "--batch"], &names)?;
        Ok(batch_answers(&out, ids.len()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_batch_answers_each_name_in_order() {
        // A missing name and a tree give nothing; a cut answer gives nothing for the rest.
        let out = b"aa blob 4\na\nb\n\nbb missing\ncc tree 1\nx\ndd blob 0\n\nee blob 9\ncut";
        assert_eq!(
            batch_answers(out, 6),
            vec![
                Some("a\nb\n".to_owned()),
                None,
                None,
                Some(String::new()),
                None,
                None
            ]
        );
    }
}
