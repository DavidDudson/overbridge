use ob_shellview::Vocabulary;
use std::path::Path;

use serde_json::Value;

use crate::risk::{LOCAL_REVIEW, Overrides};
use crate::{RootLayers, load_root_layers, registry, resolve_config};

// Hooks and the guard never call gh, so the role they read is cached here.
const ROLES_FILE: &str = ".overbridge/repo-roles.json";

#[must_use]
pub fn local_review(explicit: Option<bool>, permission: Option<&str>) -> bool {
    explicit.unwrap_or_else(|| {
        !permission.is_some_and(|role| role.trim().eq_ignore_ascii_case("ADMIN"))
    })
}

fn setting(value: &Value, pointer: &str) -> Option<bool> {
    value.pointer(pointer).and_then(Value::as_bool)
}

fn explicit(root: &Path, layers: &RootLayers, repo: Option<&str>) -> Option<bool> {
    let owner = registry(root)
        .into_iter()
        .find(|(name, _slug)| Some(name.as_str()) == repo)
        .and_then(|(_name, slug)| slug.split('/').next().map(str::to_owned));

    // No repo file layer: a checked-out branch must not turn its own review off.
    resolve_config(None, repo, layers.file(), layers, owner.as_deref()).map_or(
        Some(true),
        |found| {
            setting(&found, "/agent/localReview")
                .or_else(|| setting(layers.to_json(), "/watch/localReview"))
        },
    )
}

fn cached_role(root: &Path, repo: &str) -> Option<String> {
    let text = std::fs::read_to_string(repo_roles_path(root)).ok()?;
    let roles: Value = serde_json::from_str(&text).ok()?;

    roles.get(repo)?.as_str().map(str::to_owned)
}

#[must_use]
pub fn repo_roles_path(root: &Path) -> std::path::PathBuf {
    root.join(ROLES_FILE)
}

#[must_use]
pub fn wants_repo_role(root: &Path, repo: &str, vocabulary: Vocabulary) -> bool {
    load_root_layers(&root.join("config.yml"), vocabulary).is_ok_and(|layers| {
        explicit(root, &layers, Some(repo)).is_none() && cached_role(root, repo).is_none()
    })
}

#[must_use]
pub fn needs_local_review<Name: AsRef<str>>(
    root: &Path,
    ws: Option<&str>,
    repos: impl IntoIterator<Item = Name>,
    vocabulary: Vocabulary,
) -> bool {
    let Ok(overrides) = Overrides::read(root, ws) else {
        return true;
    };
    if let Some(set) = overrides.flag(LOCAL_REVIEW) {
        return set;
    }
    let Ok(layers) = load_root_layers(&root.join("config.yml"), vocabulary) else {
        return true;
    };
    let mut each = repos.into_iter().peekable();

    if each.peek().is_none() {
        return explicit(root, &layers, None).unwrap_or(true);
    }

    each.any(|repo| {
        let name = repo.as_ref();

        local_review(
            explicit(root, &layers, Some(name)),
            cached_role(root, name).as_deref(),
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    #[test]
    fn resolves_by_setting_then_role() {
        let cases: [(Option<bool>, Option<&str>, bool); 7] = [
            (None, Some("ADMIN"), false),
            (None, Some("admin"), false),
            (None, Some("MAINTAIN"), true),
            (None, Some("WRITE"), true),
            (None, None, true),
            (Some(true), Some("ADMIN"), true),
            (Some(false), Some("WRITE"), false),
        ];
        for (set, role, want) in cases {
            assert_eq!(local_review(set, role), want, "{set:?} {role:?}");
        }
    }

    #[test]
    fn a_workspace_needs_it_when_any_repo_does() {
        let cases: [(&str, &[&str], bool); 9] = [
            ("", &["mine"], false),
            ("", &["theirs"], true),
            ("", &["unread"], true),
            ("", &["mine", "theirs"], true),
            ("watch:\n  local-review: true\n", &["mine"], true),
            (
                "watch:\n  local-review: true\nrepos:\n  mine:\n    agent:\n      local-review: false\n",
                &["mine"],
                false,
            ),
            (
                "owners:\n  acme:\n    agent:\n      local-review: false\n",
                &["theirs"],
                false,
            ),
            ("watch:\n  local-review: false\n", &[], false),
            ("defaults:\n  agent:\n    local-review: false\n", &[], false),
        ];
        for (config, repos, want) in cases {
            let root = tempfile::tempdir().unwrap();
            std::fs::create_dir_all(root.path().join(".overbridge")).unwrap();
            std::fs::write(
                repo_roles_path(root.path()),
                r#"{"mine":"ADMIN","theirs":"MAINTAIN"}"#,
            )
            .unwrap();
            std::fs::write(
                root.path().join("repos.toml"),
                "[repos.theirs]\nurl = \"git@github.com:Acme/theirs.git\"\n",
            )
            .unwrap();
            std::fs::write(
                root.path().join("config.yml"),
                format!("version: 1\n{config}"),
            )
            .unwrap();

            assert_eq!(
                needs_local_review(
                    root.path(),
                    None,
                    repos,
                    ob_provider_all::PROVIDERS.vocabulary()
                ),
                want,
                "{config:?} {repos:?}"
            );
        }
    }
}
