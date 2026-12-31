//! Running `git`: one bounded call, with its stdin and the stderr of a failure.

use std::path::Path;
use std::process::Command;
use std::time::Duration;

use ob_spawn::Group;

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

    /// The NUL-ended paths of `paths` that git ignores.
    ///
    /// # Errors
    /// As [`Self::run`].
    fn ignored(&self, dir: &Path, paths: &str) -> Result<String, Failure> {
        self.run(dir, &["check-ignore", "-z", "--stdin"], paths)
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

    fn exec(
        &self,
        dir: &Path,
        index: Option<&Path>,
        args: &[&str],
        input: &str,
    ) -> Result<ob_spawn::Finished, Failure> {
        let mut command = Command::new("git");
        command
            .args(args)
            .current_dir(dir)
            .envs(index.map(|path| ("GIT_INDEX_FILE", path)));
        ob_meter::count_spawn("git", args);
        let done = ob_spawn::run(&mut command, input.as_bytes(), self.timeout, Group::Shared)
            .map_err(Failure::from)?;
        if done.timed_out {
            return Err(Failure::new(format!(
                "git {} in {} timed out",
                args.join(" "),
                dir.display()
            )));
        }
        Ok(done)
    }

    fn bytes(
        &self,
        dir: &Path,
        index: Option<&Path>,
        args: &[&str],
        input: &str,
    ) -> Result<Vec<u8>, Failure> {
        let done = self.exec(dir, index, args, input)?;
        if done.status.success() {
            Ok(done.stdout)
        } else {
            Err(failed(args, &done))
        }
    }
}

fn failed(args: &[&str], done: &ob_spawn::Finished) -> Failure {
    Failure::new(format!(
        "git {} failed: {}",
        args.join(" "),
        lossy(&done.stderr).trim()
    ))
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

    fn ignored(&self, dir: &Path, paths: &str) -> Result<String, Failure> {
        let args = ["check-ignore", "-z", "--stdin"];
        let done = self.exec(dir, None, &args, paths)?;
        // exit 1 says that none is ignored
        if done.status.success() || done.status.code() == Some(1) {
            Ok(lossy(&done.stdout))
        } else {
            Err(failed(&args, &done))
        }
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
