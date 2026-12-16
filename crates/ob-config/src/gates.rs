//! The CI gates a repo's root config sets (ports of `src/ci-gate.ts` and `gateOfSlug` in `src/prlist-refresh.ts`), and the repo registry
//! (`repos.toml`, as `repoBySlug` reads it) that names a slug's config layer. A gate pattern is handed back as text: the caller compiles
//! it with the regex engine whose matching it must equal.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;

use crate::{RootLayers, resolve_config};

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
    resolve_config(None, repo, layers.file(), layers, Some(owner))
        .ok()
        .and_then(|ch| {
            ch.pointer("/ci/gates")?.as_array().map(|group| {
                group
                    .iter()
                    .filter_map(|pred| pred.as_str().map(str::to_owned))
                    .collect()
            })
        })
        .unwrap_or_default()
}

/// The patterns as one alternation (`gatesRegex`; the caller matches it case-insensitively); none for no patterns.
fn gates_pattern(patterns: &[String]) -> Option<String> {
    (!patterns.is_empty()).then(|| {
        patterns
            .iter()
            .map(|pred| format!("(?:{pred})"))
            .collect::<Vec<_>>()
            .join("|")
    })
}

/// The gate matcher of a repo slug, looked up once per slug.
///
/// `compile` turns the alternation into the caller's matcher (case
/// insensitive) or none when its engine rejects it, so every caller keeps the engine whose matching it must equal.
pub fn gate_lookup<'a, Message: Clone + 'a>(
    layers: &'a RootLayers,
    root: &Path,
    compile: impl Fn(&str) -> Option<Message> + 'a,
) -> impl Fn(&str) -> Option<Message> + 'a {
    let repos = registry(root);
    let known: RefCell<HashMap<String, Option<Message>>> = RefCell::default();
    move |slug| {
        let key = slug.to_lowercase();
        known
            .borrow_mut()
            .entry(key.clone())
            .or_insert_with(|| {
                let name = repos
                    .iter()
                    .find(|(_, state)| *state == key)
                    .map(|(count, _)| count.as_str());
                let owner = slug.split('/').next().unwrap_or_default();
                gates_pattern(&gate_patterns(layers, name, owner)).and_then(|pred| compile(&pred))
            })
            .clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{parse_yaml, root_layers_from};
    use pretty_assertions::assert_eq;
    use regex::RegexBuilder;
    fn meta() -> tempfile::TempDir {
        tempfile::tempdir().unwrap()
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
        let yaml = parse_yaml(
            "owners:\n  acme:\n    ci:\n      gates: ['^deploy']\nrepos:\n  widget:\n    ci:\n      gates: ['^release']\n",
            "config.yml",
        )
        .unwrap();
        let layers = root_layers_from(Some(&yaml), "config.yml").unwrap();
        let gate = gate_lookup(&layers, root.path(), |pred| {
            RegexBuilder::new(pred).case_insensitive(true).build().ok()
        });
        let hit = |slug: &str, check: &str| gate(slug).is_some_and(|group| group.is_match(check));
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
