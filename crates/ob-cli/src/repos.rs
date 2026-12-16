//! `overbridge repo ls`, from `repos.toml`.

use crate::env::Env;
use crate::table;

/// The registry table, or None when `repos.toml` is one TypeScript must judge.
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
    use pretty_assertions::assert_eq;

    fn env(root: &std::path::Path) -> Env {
        Env {
            root: root.to_path_buf(),
            cwd: root.to_path_buf(),
            name: None,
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
