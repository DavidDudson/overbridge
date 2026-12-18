//! The stack facts the watch tick asks the TS `watch effect` for.
//!
//! The stack catalogs and claim owner come from `ob-stacks`; the registered repos' `owner/name` slugs (`slugOf`, `loadRepos`, `ownerRepo`) are read here.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;
use serde::Serialize;

pub use ob_stacks::{
    Cover, Layer, Stack, StackError, bare_path, containing, cover, current_branch, display_stacks,
    holder, holder_of, issue_of, local_stacks, stack_branches, worktree_path,
};

/// One repo's entry of the facts `stacks` map.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StackFacts {
    pub display: Vec<Vec<String>>,
    pub local: Vec<Vec<Layer>>,
}

/// `stacks` of `watchFacts`: for each repo, the display and local stacks. A repo whose catalogs cannot be read has no
/// entry (TS catches the throw), whichever of the two reads fails.
#[must_use]
pub fn stack_facts<'a>(
    root: &Path,
    repos: impl IntoIterator<Item = &'a str>,
) -> BTreeMap<String, StackFacts> {
    repos
        .into_iter()
        .filter_map(|repo| {
            let display = display_stacks(root, repo).ok()?;
            let local = local_stacks(root, repo).ok()?;

            Some((
                repo.to_owned(),
                StackFacts {
                    display: display
                        .iter()
                        .map(|text_s| {
                            text_s
                                .layers
                                .iter()
                                .map(|left| left.branch.clone())
                                .collect()
                        })
                        .collect(),
                    local: local.into_iter().map(|text_s| text_s.layers).collect(),
                },
            ))
        })
        .collect()
}

static GITHUB_REMOTE: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"github\.com[:/]([^/\s]+)/([^/\s]+?)(?:\.git)?/?$").ok());

/// `ownerRepo` of `src/repo-slug.ts`: `owner/name` of a GitHub remote URL, none for any other host.
#[must_use]
pub fn owner_repo(url: &str) -> Option<String> {
    let caps = GITHUB_REMOTE.as_ref()?.captures(url)?;

    Some(format!(
        "{}/{}",
        caps.get(1)?.as_str(),
        caps.get(2)?.as_str()
    ))
}

/// `repos` of `watchFacts`: every registered repo and its `slugOf`.
///
/// The repos are in `repos.toml` under `root` (none when the file is missing), each with its
/// `slugOf` (null for a non-GitHub url). An error where `loadRepos` fails: a file that is not TOML, or a repo with no url.
///
/// # Errors
///
/// Returns `Err` when `repos.toml` cannot be read or parsed, or a repo has no url.
pub fn repo_slugs(root: &Path) -> Result<BTreeMap<String, Option<String>>, String> {
    let path = root.join("repos.toml");
    let text = match std::fs::read_to_string(&path) {
        Ok(ticket) => ticket,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(BTreeMap::new()),
        Err(err) => return Err(format!("{}: {err}", path.display())),
    };

    slugs_of(&text)
}

fn slugs_of(text: &str) -> Result<BTreeMap<String, Option<String>>, String> {
    let data: toml::Table = toml::from_str(text).map_err(|err| format!("repos.toml: {err}"))?;
    let Some(toml::Value::Table(repos)) = data.get("repos") else {
        return Ok(BTreeMap::new());
    };

    repos
        .iter()
        .map(|(name, spec)| {
            let url = spec
                .as_table()
                .and_then(|ticket| ticket.get("url"))
                .and_then(toml::Value::as_str)
                .filter(|unit| !unit.is_empty())
                .ok_or_else(|| format!("repos.toml: repos.{name} has no url"))?;

            Ok((name.clone(), owner_repo(url)))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    const CATALOG: &str = r#"{"stacks":[{"number":7,"trunk":{"branch":"main"},"branches":[{"branch":"a","pullRequest":{"number":1}},{"branch":"b"}]}]}"#;

    fn write(path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn root_with(shared: Option<&str>) -> tempfile::TempDir {
        let root = tempfile::tempdir().unwrap();
        let bare = bare_path(root.path(), "app");
        std::fs::create_dir_all(&bare).unwrap();
        if let Some(text) = shared {
            write(&bare.join("gh-stack"), text);
        }

        root
    }

    #[test]
    fn any_bad_catalog_drops_the_repo_from_the_facts() {
        let root = root_with(Some(CATALOG));
        write(
            &bare_path(root.path(), "app").join("worktrees/w1/gh-stack"),
            "{",
        );

        assert_eq!(stack_facts(root.path(), ["app"]).len(), 0);
    }

    #[test]
    fn facts_have_the_json_shape_of_the_ts_snapshot() {
        let root = root_with(Some(CATALOG));
        let facts = stack_facts(root.path(), ["app", "unclaimed-but-missing"]);

        assert_eq!(
            serde_json::to_string(&facts).unwrap(),
            r#"{"app":{"display":[["a","b"]],"local":[[{"branch":"a","pr":1},{"branch":"b"}]]},"unclaimed-but-missing":{"display":[],"local":[]}}"#
        );
    }

    #[rstest]
    #[case("git@github.com:Acme/Widget.git", Some("Acme/Widget"))]
    #[case("https://github.com/acme/widget/", Some("acme/widget"))]
    #[case("https://github.com/acme/widget", Some("acme/widget"))]
    #[case("https://gitlab.com/acme/widget", None)]
    #[case("git@github.com:acme/widget.git extra", None)]
    fn owner_repo_reads_github_remotes(#[case] url: &str, #[case] want: Option<&str>) {
        assert_eq!(owner_repo(url).as_deref(), want);
    }

    #[test]
    fn slugs_cover_every_registered_repo_and_null_for_other_hosts() {
        let root = tempfile::tempdir().unwrap();
        assert_eq!(repo_slugs(root.path()).unwrap(), BTreeMap::new());

        write(
            &root.path().join("repos.toml"),
            "[repos.a]\nurl = \"git@github.com:Acme/A.git\"\n[repos.b]\nurl = \"https://example.com/b\"\ndefault_branch = \"dev\"\n",
        );

        assert_eq!(
            repo_slugs(root.path()).unwrap(),
            BTreeMap::from([
                ("a".to_owned(), Some("Acme/A".to_owned())),
                ("b".to_owned(), None)
            ])
        );
    }

    #[rstest]
    #[case::no_url("[repos.a]\ndefault_branch = \"x\"\n")]
    #[case::empty_url("[repos.a]\nurl = \"\"\n")]
    #[case::not_toml("[repos")]
    fn a_registry_loadrepos_rejects_is_an_error(#[case] text: &str) {
        assert!(slugs_of(text).is_err());
    }
}
