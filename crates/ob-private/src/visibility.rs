//! Who can read a GitHub repo, cached for a few minutes: a repo can be made public later, so no answer is kept long.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

const TTL: Duration = Duration::from_secs(300);
const LIMIT: Duration = Duration::from_secs(8);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Visibility {
    Public,
    /// Private, or internal to an organisation.
    Private,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
struct Entry {
    visibility: Visibility,
    at: u64,
}

/// Answers kept in one file, so short-lived processes share them.
#[derive(Debug)]
pub struct Cache {
    file: PathBuf,
    now: u64,
    entries: BTreeMap<String, Entry>,
}

impl Cache {
    #[must_use]
    pub fn open(dir: &Path, now: SystemTime) -> Self {
        let file = dir.join("visibility.json");
        let entries = std::fs::read(&file)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        let now = now
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_secs());

        Self { file, now, entries }
    }

    /// The cached or looked-up visibility of `owner/name`; `None` when nobody can say.
    pub fn of(
        &mut self,
        slug: &str,
        lookup: impl Fn(&str) -> Option<Visibility>,
    ) -> Option<Visibility> {
        let key = slug.to_ascii_lowercase();
        let fresh = self.entries.get(&key).filter(|entry| {
            self.now
                .checked_sub(entry.at)
                .is_some_and(|age| age < TTL.as_secs())
        });
        if let Some(entry) = fresh {
            return Some(entry.visibility);
        }

        let visibility = lookup(slug)?;
        self.entries.insert(
            key,
            Entry {
                visibility,
                at: self.now,
            },
        );
        // A lost write costs only another lookup.
        if let Ok(bytes) = serde_json::to_vec(&self.entries) {
            drop(ob_fs::write_atomic(&self.file, &bytes));
        }

        Some(visibility)
    }
}

/// Asks GitHub through `gh`; a failure of any kind is no answer.
#[must_use]
pub fn ask_github(slug: &str) -> Option<Visibility> {
    let path = format!("repos/{slug}");

    ask("gh", &["api", path.as_str(), "--jq", ".visibility"])
}

/// Runs `program` itself: `ob-provider-github-run`'s runner brings an HTTP stack the hooks must not link.
fn ask(program: &str, args: &[&str]) -> Option<Visibility> {
    let done = ob_spawn::capture(Command::new(program).args(args), LIMIT).ok()?;

    ob_meter::gh::spawned(program, args, done.success, &done.stderr);

    parse(done.success, &done.stdout)
}

fn parse(ok: bool, stdout: &str) -> Option<Visibility> {
    match stdout.trim() {
        "public" if ok => Some(Visibility::Public),
        "private" | "internal" if ok => Some(Visibility::Private),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, UNIX_EPOCH};

    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::{Cache, Visibility, parse};

    #[rstest]
    #[case::public(true, "public\n", Some(Visibility::Public))]
    #[case::internal(true, "internal\n", Some(Visibility::Private))]
    #[case::failed(false, "private\n", None)]
    #[case::other(true, "null\n", None)]
    fn reads_only_a_clear_answer(
        #[case] ok: bool,
        #[case] out: &str,
        #[case] want: Option<Visibility>,
    ) {
        assert_eq!(parse(ok, out), want);
    }

    #[test]
    fn an_answer_expires() {
        let dir = tempfile::tempdir().unwrap();
        let at = |secs| UNIX_EPOCH + Duration::from_secs(secs);
        let private = |_: &str| Some(Visibility::Private);
        let public = |_: &str| Some(Visibility::Public);
        Cache::open(dir.path(), at(1000)).of("o/r", private);

        let soon = Cache::open(dir.path(), at(1200)).of("O/R", public);
        let later = Cache::open(dir.path(), at(1400)).of("o/r", public);

        assert_eq!(
            (soon, later),
            (Some(Visibility::Private), Some(Visibility::Public))
        );
    }
}
