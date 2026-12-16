//! What the PR list route reads besides GitHub: the webhook hints (port of `src/watch-hints.ts`), the repo registry
//! (`repos.toml`, as `repoBySlug` reads it) and a repo's CI gate pattern (`gateOfSlug` in `src/prlist-refresh.ts`).

use std::cell::RefCell;
use std::collections::HashMap;
use std::io::Write as _;
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use ob_config::RootLayers;
use regex::{Regex, RegexBuilder};
use serde_json::Value;

use crate::webhook_run::hints_path;

/// A hint older than this is dropped: the reconcile poll has long since covered it.
pub const HINT_MAX_AGE_MS: u64 = 15 * 60_000;

fn taken_path(meta: &Path) -> PathBuf {
    let mut name = hints_path(meta).into_os_string();
    name.push(".taken");
    PathBuf::from(name)
}

fn append(path: &Path, text: &str) -> std::io::Result<()> {
    std::fs::OpenOptions::new()
        .append(true)
        .create(true)
        .mode(0o600)
        .open(path)?
        .write_all(text.as_bytes())
}

/// Whether a line of the hints file is a hint young enough to count: an object with a `repo` and an `at`.
fn young_hint(line: &str, now: u64) -> bool {
    let Ok(Value::Object(item)) = serde_json::from_str::<Value>(line) else {
        return false;
    };
    let repo = item
        .get("repo")
        .and_then(Value::as_str)
        .is_some_and(|reply| !reply.is_empty());
    let at = item.get("at").and_then(Value::as_u64);
    repo && at.is_some_and(|at| now.saturating_sub(at) <= HINT_MAX_AGE_MS)
}

/// Take the hints the webhook receiver appended and count the young ones, those left from an earlier take included. The live
/// file is renamed first, so a hint appended meanwhile lands in a fresh file and none is lost or read twice; the taken file
/// stays until [`drop_hints`].
#[must_use]
pub fn take_hints(meta: &Path, now: u64) -> usize {
    let live = hints_path(meta);
    let taken = taken_path(meta);
    let fresh = meta.join(format!("watch-hints.jsonl.{}.new", std::process::id()));
    if ob_fs::move_path(&live, &fresh).is_ok()
        && let Ok(text) = std::fs::read_to_string(&fresh)
    {
        let _kept = append(&taken, &text).is_ok();
    }
    let _gone = std::fs::remove_file(&fresh).is_ok();
    std::fs::read_to_string(&taken).map_or(0, |time| {
        time.lines().filter(|line| young_hint(line, now)).count()
    })
}

/// Delete the hints [`take_hints`] counted, once the read they asked for is written.
pub fn drop_hints(meta: &Path) {
    let _gone = std::fs::remove_file(taken_path(meta)).is_ok();
}

static OWNER_REPO: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"github\.com[:/]([^/\s]+)/([^/\s]+?)(?:\.git)?/?$").ok());

/// `owner/name` of a GitHub remote URL.
fn owner_repo(url: &str) -> Option<String> {
    let caps = OWNER_REPO.as_ref()?.captures(url)?;
    Some(format!(
        "{}/{}",
        caps.get(1)?.as_str(),
        caps.get(2)?.as_str()
    ))
}

/// The registered repos in file order, each as (name, lower-cased `owner/name`). None when `repos.toml` is missing or unreadable.
#[must_use]
pub fn registry(root: &Path) -> Vec<(String, String)> {
    let Ok(text) = std::fs::read_to_string(root.join("repos.toml")) else {
        return Vec::new();
    };
    let Ok(data) = toml::from_str::<toml::Table>(&text) else {
        return Vec::new();
    };
    let Some(toml::Value::Table(repos)) = data.get("repos") else {
        return Vec::new();
    };
    repos
        .iter()
        .filter_map(|(name, spec)| {
            let url = spec.as_table()?.get("url")?.as_str()?;
            Some((name.clone(), owner_repo(url)?.to_lowercase()))
        })
        .collect()
}

/// `ci.gates` of the root layers for a repo (its registered name, if any) under `owner`; none when the config will not resolve.
fn gate_patterns(layers: &RootLayers, repo: Option<&str>, owner: &str) -> Vec<String> {
    ob_config::resolve_config(None, repo, layers.file(), layers, Some(owner))
        .ok()
        .and_then(|item| {
            item.pointer("/ci/gates")?.as_array().map(|guard| {
                guard
                    .iter()
                    .filter_map(|entry| entry.as_str().map(str::to_owned))
                    .collect()
            })
        })
        .unwrap_or_default()
}

/// The patterns as one case-insensitive alternation (`gatesRegex`); none for no patterns or one the engine rejects.
fn gates_regex(patterns: &[String]) -> Option<Regex> {
    if patterns.is_empty() {
        return None;
    }
    let all = patterns
        .iter()
        .map(|item| format!("(?:{item})"))
        .collect::<Vec<_>>()
        .join("|");
    RegexBuilder::new(&all).case_insensitive(true).build().ok()
}

/// The gate pattern of a repo slug, looked up once per slug.
pub fn gate_lookup<'a>(layers: &'a RootLayers, root: &Path) -> impl Fn(&str) -> Option<Regex> + 'a {
    let repos = registry(root);
    let known: RefCell<HashMap<String, Option<Regex>>> = RefCell::default();
    move |slug| {
        let key = slug.to_lowercase();
        known
            .borrow_mut()
            .entry(key.clone())
            .or_insert_with(|| {
                let name = repos
                    .iter()
                    .find(|(_, text)| *text == key)
                    .map(|(count, _)| count.as_str());
                let owner = slug.split('/').next().unwrap_or_default();
                gates_regex(&gate_patterns(layers, name, owner))
            })
            .clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    const NOW: u64 = 10_000_000;

    fn meta() -> tempfile::TempDir {
        tempfile::tempdir().unwrap()
    }

    #[test]
    fn hints_count_until_dropped_and_old_or_malformed_lines_do_not() {
        let item = meta();
        let young = format!(
            r#"{{"repo":"o/r","at":{},"numbers":[1],"event":"x","delivery":"d"}}"#,
            NOW - 1000
        );
        let old = format!(r#"{{"repo":"o/r","at":{}}}"#, NOW - HINT_MAX_AGE_MS - 1);
        std::fs::write(
            hints_path(item.path()),
            format!("{young}\n{old}\nnot json\n{{\"repo\":\"\",\"at\":{NOW}}}\n"),
        )
        .unwrap();
        assert_eq!(take_hints(item.path(), NOW), 1);
        assert!(!hints_path(item.path()).exists(), "the live file was taken");
        // an earlier take stays until dropped, so a crash before the read is written loses nothing
        assert_eq!(take_hints(item.path(), NOW), 1);
        drop_hints(item.path());
        assert_eq!(take_hints(item.path(), NOW), 0);
    }

    #[test]
    fn a_remote_url_reads_as_owner_and_name() {
        for (url, want) in [
            ("git@github.com:Acme/Widget.git", Some("Acme/Widget")),
            ("https://github.com/acme/widget/", Some("acme/widget")),
            ("https://gitlab.com/acme/widget", None),
        ] {
            assert_eq!(owner_repo(url).as_deref(), want, "{url}");
        }
    }

    #[test]
    fn gates_follow_the_owner_and_the_registered_repo() {
        let root = meta();
        std::fs::write(
            root.path().join("repos.toml"),
            "[repos.widget]\nurl = \"git@github.com:Acme/Widget.git\"\n",
        )
        .unwrap();
        let yaml = ob_config::parse_yaml(
            "owners:\n  acme:\n    ci:\n      gates: ['^deploy']\nrepos:\n  widget:\n    ci:\n      gates: ['^release']\n",
            "config.yml",
        )
        .unwrap();
        let layers = ob_config::root_layers_from(Some(&yaml), "config.yml").unwrap();
        let gate = gate_lookup(&layers, root.path());
        let hit = |slug: &str, check: &str| gate(slug).is_some_and(|guard| guard.is_match(check));
        assert!(hit("Acme/Widget", "RELEASE prod"), "the repo layer");
        assert!(
            !hit("acme/widget", "deploy prod"),
            "the repo layer replaces the owner's list"
        );
        assert!(
            hit("acme/other", "Deploy prod"),
            "the owner layer, case-insensitive"
        );
        assert!(gate("nobody/else").is_none());
    }
}
