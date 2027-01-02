use std::path::Path;

use serde_json::{Map, Value};

pub fn record_repo_role(root: &Path, repo: &str, role: Option<&str>) {
    let path = ob_config::repo_roles_path(root);
    let mut roles = ob_fs::read_json::<Map<String, Value>>(&path)
        .ok()
        .flatten()
        .unwrap_or_default();
    let read = role.map(str::trim).filter(|text| !text.is_empty());
    let before = roles.get(repo).and_then(Value::as_str);

    if before == read {
        return;
    }
    match read {
        Some(text) => roles.insert(repo.to_owned(), text.into()),
        None => roles.remove(repo),
    };

    drop(ob_fs::write_json(&path, &roles));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_role_that_reads_lifts_the_review_and_an_unreadable_one_restores_it() {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(root.path().join(".overbridge")).unwrap();
        std::fs::write(root.path().join("config.yml"), "version: 1\n").unwrap();
        let needs = || {
            ob_config::needs_local_review(
                root.path(),
                None,
                ["app"],
                ob_provider_all::PROVIDERS.vocabulary(),
            )
        };

        record_repo_role(root.path(), "app", Some("ADMIN"));
        assert!(!needs());

        record_repo_role(root.path(), "app", None);
        assert!(needs());
    }
}
