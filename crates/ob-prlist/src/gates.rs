//! The CI gates (ports of `src/ci-gate.ts` and `gateOfSlug` in `src/prlist-refresh.ts`): which pending checks a repo's root config
//! says do not count, and the repo registry (`repos.toml`, as `repoBySlug` reads it) that names a slug's config layer.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::Path;
use std::sync::LazyLock;

use ob_config::RootLayers;
use regex::Regex;
use serde_json::{Map, Value};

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
        .and_then(|c| {
            c.pointer("/ci/gates")?.as_array().map(|g| {
                g.iter()
                    .filter_map(|p| p.as_str().map(str::to_owned))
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
            .map(|p| format!("(?:{p})"))
            .collect::<Vec<_>>()
            .join("|")
    })
}

/// The gate matcher of a repo slug, looked up once per slug. `compile` turns the alternation into the caller's matcher (case
/// insensitive) or none when its engine rejects it, so every caller keeps the engine whose matching it must equal.
pub fn gate_lookup<'a, M: Clone + 'a>(
    layers: &'a RootLayers,
    root: &Path,
    compile: impl Fn(&str) -> Option<M> + 'a,
) -> impl Fn(&str) -> Option<M> + 'a {
    let repos = registry(root);
    let known: RefCell<HashMap<String, Option<M>>> = RefCell::default();
    move |slug| {
        let key = slug.to_lowercase();
        known
            .borrow_mut()
            .entry(key.clone())
            .or_insert_with(|| {
                let name = repos
                    .iter()
                    .find(|(_, s)| *s == key)
                    .map(|(n, _)| n.as_str());
                let owner = slug.split('/').next().unwrap_or_default();
                gates_pattern(&gate_patterns(layers, name, owner)).and_then(|p| compile(&p))
            })
            .clone()
    }
}

fn only_gates(row: &Map<String, Value>, gate: Option<&dyn Fn(&str) -> bool>) -> bool {
    let Some(gate) = gate else { return false };
    let pending = row
        .get("pending")
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice);
    row.get("ci").and_then(Value::as_str) == Some("pending")
        && row.get("checksCut") != Some(&Value::Bool(true))
        && !pending.is_empty()
        && pending.iter().all(|n| n.as_str().is_some_and(gate))
}

/// A row with its CI gates applied: a pending row whose pending checks are all gates reads as passing, with `gated` set.
/// A row gated before is first put back to pending, so a gate that no longer applies lets it go.
#[must_use]
pub fn gate_row(row: &Value, gate: Option<&dyn Fn(&str) -> bool>) -> Value {
    let Some(fields) = row.as_object() else {
        return row.clone();
    };
    let was_gated = fields
        .get("gated")
        .is_some_and(|g| !matches!(g, Value::Null | Value::Bool(false)));
    let mut raw = fields.clone();
    if was_gated {
        raw.shift_remove("gated");
        raw.insert("ci".into(), "pending".into());
    }
    if only_gates(&raw, gate) {
        raw.insert("ci".into(), "success".into());
        raw.insert("gated".into(), true.into());
    }
    Value::Object(raw)
}

/// `rows` with each repo's gates applied; `gate_of` gives the matcher of a repo slug (`owner/name`).
#[must_use]
pub fn gate_rows<M>(
    rows: &[Value],
    gate_of: impl Fn(&str) -> Option<M>,
    is_gate: impl Fn(&M, &str) -> bool,
) -> Vec<Value> {
    rows.iter()
        .map(|row| {
            let slug = row.get("repo").and_then(Value::as_str).unwrap_or("");
            let gate = gate_of(slug);
            let check = |name: &str| gate.as_ref().is_some_and(|g| is_gate(g, name));
            let check: &dyn Fn(&str) -> bool = &check;
            gate_row(row, gate.as_ref().map(|_| check))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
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
        let yaml = ob_config::parse_yaml(
            "owners:\n  acme:\n    ci:\n      gates: ['^deploy']\nrepos:\n  widget:\n    ci:\n      gates: ['^release']\n",
            "config.yml",
        )
        .unwrap();
        let layers = ob_config::root_layers_from(Some(&yaml), "config.yml").unwrap();
        let gate = gate_lookup(&layers, root.path(), |p| {
            RegexBuilder::new(p).case_insensitive(true).build().ok()
        });
        let hit = |slug: &str, check: &str| gate(slug).is_some_and(|g| g.is_match(check));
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
