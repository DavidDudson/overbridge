//! `overbridge repo ls`, from `repos.toml`.

use ob_ids::GithubRepo;
use ob_termtext::table;

use crate::env::Env;

/// The lower-cased GitHub owner of the remote of `repo`, read through the `owners` of `layers`, the
/// root config layers as JSON.
///
/// None when no layer needs one, the repo is not registered or its remote is not on GitHub. The
/// outer None is a registry or remote this cannot judge (TOML, a non-ASCII URL).
pub fn owner_of(env: &Env, layers: &serde_json::Value, repo: &str) -> Option<Option<String>> {
    if layers
        .get("owners")
        .and_then(serde_json::Value::as_object)
        .is_none_or(serde_json::Map::is_empty)
    {
        return Some(None);
    }
    let text = match std::fs::read_to_string(env.root.join("repos.toml")) {
        Ok(ticket) => ticket,
        Err(entry) if entry.kind() == std::io::ErrorKind::NotFound => return Some(None),
        Err(_) => return None,
    };
    let data: toml::Table = toml::from_str(&text).ok()?;
    let Some(toml::Value::Table(repos)) = data.get("repos") else {
        return Some(None);
    };

    // one repo with no url means no owner for any
    let urls: Option<Vec<(&str, &str)>> = repos
        .iter()
        .map(|(name, spec)| {
            let url = spec
                .as_table()?
                .get("url")?
                .as_str()
                .filter(|user| !user.is_empty())?;

            Some((name.as_str(), url))
        })
        .collect();
    let Some(urls) = urls else { return Some(None) };
    let Some((_, url)) = urls.iter().find(|(name, _)| *name == repo) else {
        return Some(None);
    };

    Some(
        url.parse::<GithubRepo>()
            .ok()
            .map(|repo| repo.owner().as_ref().to_ascii_lowercase()),
    )
}

/// The registry table, or None for a `repos.toml` this cannot judge.
#[must_use]
pub fn list(env: &Env) -> Option<String> {
    let text = match std::fs::read_to_string(env.root.join("repos.toml")) {
        Ok(item) => item,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(_) => return None,
    };

    Some(table::render(
        &["repo", "url", "default", "cloned"],
        &rows(env, &text)?,
    ))
}

fn rows(env: &Env, text: &str) -> Option<Vec<Vec<String>>> {
    let data: toml::Table = toml::from_str(text).ok()?;
    let Some(toml::Value::Table(repos)) = data.get("repos") else {
        return Some(Vec::new());
    };

    repos
        .iter()
        .map(|(name, spec)| {
            let spec = spec.as_table()?;
            let url = spec.get("url")?.as_str().filter(|unit| !unit.is_empty())?;
            let default = match spec.get("default_branch") {
                Some(toml::Value::String(byte)) => byte.as_str(),
                _ => "(remote HEAD)",
            };
            let cloned = env.root.join(".bare").join(format!("{name}.git")).exists();

            Some(vec![
                name.clone(),
                url.to_owned(),
                default.to_owned(),
                if cloned { "yes" } else { "no" }.to_owned(),
            ])
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use ob_config::RootLayers;
    use pretty_assertions::assert_eq;

    fn env(root: &std::path::Path) -> Env {
        Env {
            root: root.to_path_buf(),
            cwd: root.to_path_buf(),
            name: None,
            vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
        }
    }

    #[test]
    fn repos_list_in_file_order_with_defaults_and_clone_state() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join(".bare/zeta.git")).unwrap();
        std::fs::write(
            dir.path().join("repos.toml"),
            "[repos.zeta]\nurl = \"git@github.com:a/zeta.git\"\ndefault_branch = \"trunk\"\n\n[repos.alpha]\nurl = \"u\"\n\n[sidebar]\nwidth = 60\n",
        )
        .unwrap();

        assert_eq!(
            list(&env(dir.path())).unwrap(),
            "repo   url                        default        cloned\nzeta   git@github.com:a/zeta.git  trunk          yes\nalpha  u                          (remote HEAD)  no\n"
        );
    }

    #[test]
    fn no_file_prints_the_header_alone() {
        let dir = tempfile::tempdir().unwrap();

        assert_eq!(
            list(&env(dir.path())).unwrap(),
            "repo  url  default  cloned\n"
        );
    }

    fn layers_with_owner(dir: &std::path::Path) -> RootLayers {
        std::fs::write(
            dir.join("config.yml"),
            "version: 1\nowners:\n  acme:\n    commands:\n      test: x\n",
        )
        .unwrap();

        ob_config::load_root_layers(
            &dir.join("config.yml"),
            ob_provider_all::PROVIDERS.vocabulary(),
        )
        .unwrap()
    }

    #[test]
    fn the_owner_is_the_lowercased_github_owner_of_the_remote() {
        let dir = tempfile::tempdir().unwrap();
        let layers = layers_with_owner(dir.path());
        std::fs::write(
            dir.path().join("repos.toml"),
            "[repos.a]\nurl = \"git@github.com:Acme/a.git\"\n[repos.b]\nurl = \"https://gitlab.com/acme/b\"\n[repos.c]\nurl = \"https://github.com/acme/c/\"\n",
        )
        .unwrap();
        let owner = |result: &str| owner_of(&env(dir.path()), layers.to_json(), result);

        assert_eq!(
            [owner("a"), owner("b"), owner("c"), owner("none")],
            [
                Some(Some("acme".to_owned())),
                Some(None),
                Some(Some("acme".to_owned())),
                Some(None)
            ]
        );
    }

    #[test]
    fn no_owner_layer_reads_no_registry() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("repos.toml"), "not toml [").unwrap();
        let layers = ob_config::load_root_layers(
            &dir.path().join("config.yml"),
            ob_provider_all::PROVIDERS.vocabulary(),
        )
        .unwrap();

        assert_eq!(
            owner_of(&env(dir.path()), layers.to_json(), "a"),
            Some(None)
        );
    }

    #[test]
    fn only_an_ascii_github_com_remote_names_an_owner() {
        let dir = tempfile::tempdir().unwrap();
        let layers = layers_with_owner(dir.path());
        std::fs::write(
            dir.path().join("repos.toml"),
            "[repos.a]\nurl = \"git@github.com:acm\u{e9}/a.git\"\n[repos.b]\nurl = \"https://ex\u{e4}mple.com/mirror/github.com/Acme/b.git\"\n",
        )
        .unwrap();

        // `\w` is ASCII in JavaScript, so a letter like é ends the slug and nothing matches
        assert_eq!(
            owner_of(&env(dir.path()), layers.to_json(), "a"),
            Some(None)
        );
        assert_eq!(
            owner_of(&env(dir.path()), layers.to_json(), "b"),
            Some(None)
        );
    }

    #[test]
    fn a_repo_with_no_url_is_left_to_typescript() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("repos.toml"),
            "[repos.a]\ndefault_branch = \"x\"\n",
        )
        .unwrap();

        assert_eq!(list(&env(dir.path())), None);
    }
}
