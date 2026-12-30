//! The terms overbridge can derive with no configuration: what names a repo that is not public, the internal trackers
//! and this machine's user.

use std::collections::BTreeSet;

use ob_ids::GithubRepo;
use serde_json::Value;

use crate::visibility::Visibility;

/// Shorter names match too much ordinary text.
const SHORTEST: usize = 3;

/// A registered repo and who can read it.
#[derive(Debug, Clone)]
pub struct Registered {
    pub name: String,
    pub url: String,
    pub visibility: Option<Visibility>,
}

/// The names, owners, slugs and URLs of every repo not known to be public. Never a name a public repo or `target`
/// also carries, nor an owner who also owns one.
#[must_use]
pub fn from_repos(repos: &[Registered], target: Option<&str>) -> Vec<String> {
    let slug = |repo: &Registered| repo.url.parse::<GithubRepo>().ok();
    let (public, hidden): (Vec<_>, Vec<_>) = repos
        .iter()
        .partition(|repo| repo.visibility == Some(Visibility::Public));

    let target = target.and_then(|slug| slug.split_once('/'));
    let known: BTreeSet<String> = public
        .iter()
        .flat_map(|repo| {
            let found = slug(repo);
            let parts = found.map(|found| {
                [
                    found.owner().as_ref().to_owned(),
                    found.name().as_ref().to_owned(),
                    found.to_string(),
                ]
            });
            parts.into_iter().flatten().chain([repo.name.clone()])
        })
        .chain(
            target
                .into_iter()
                .flat_map(|(owner, name)| [owner.to_owned(), name.to_owned()]),
        )
        .map(|word| word.to_ascii_lowercase())
        .collect();

    hidden
        .iter()
        .flat_map(|repo| {
            let parts = slug(repo).map(|found| {
                [
                    found.owner().as_ref().to_owned(),
                    found.name().as_ref().to_owned(),
                    found.to_string(),
                ]
            });
            parts
                .into_iter()
                .flatten()
                .chain([repo.name.clone(), repo.url.clone()])
        })
        .filter(|word| word.len() >= SHORTEST && !known.contains(&word.to_ascii_lowercase()))
        .collect()
}

/// Every Jira host and project key that any level of the config names.
#[must_use]
pub fn from_trackers(config: &Value) -> (Vec<String>, Vec<String>) {
    let mut hosts = Vec::new();
    let mut keys = Vec::new();

    walk(config, &mut |tracker| {
        if tracker.get("name").and_then(Value::as_str) != Some("jira") {
            return;
        }
        if let Some(host) = tracker.get("url").and_then(Value::as_str).and_then(host_of) {
            hosts.push(host.to_owned());
        }
        if let Some(project) = tracker.get("project").and_then(Value::as_str)
            && project.bytes().all(|byte| byte.is_ascii_alphanumeric())
        {
            keys.push(format!(r"\b{project}-\d+\b"));
        }
    });

    (hosts, keys)
}

fn walk(value: &Value, tracker: &mut impl FnMut(&Value)) {
    match value {
        Value::Object(map) => {
            for (key, inner) in map {
                if key == "project-management" {
                    tracker(inner);
                }
                walk(inner, tracker);
            }
        }
        Value::Array(items) => {
            for item in items {
                walk(item, tracker);
            }
        }
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {}
    }
}

fn host_of(url: &str) -> Option<&str> {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let host = rest.split(['/', '?', '#']).next()?;

    (!host.is_empty()).then_some(host)
}

/// The home path, the workspaces root and the user's name.
#[must_use]
pub fn from_machine(root: &str, home: Option<&str>, user: Option<&str>) -> Vec<String> {
    [Some(root), home, user]
        .into_iter()
        .flatten()
        .map(|word| word.trim_end_matches('/').to_owned())
        .filter(|word| word.len() >= SHORTEST)
        .collect()
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use serde_json::json;

    use super::{Registered, from_repos, from_trackers};
    use crate::visibility::Visibility;

    fn repo(name: &str, slug: &str, visibility: Option<Visibility>) -> Registered {
        Registered {
            name: name.to_owned(),
            url: format!("https://github.com/{slug}"),
            visibility,
        }
    }

    #[test]
    fn names_only_what_no_public_repo_shares() {
        let repos = [
            repo("tool", "jdoe/tool", Some(Visibility::Public)),
            repo("vault", "jdoe/vault", Some(Visibility::Private)),
            repo("billing", "globex/billing", None),
        ];

        let got = from_repos(&repos, Some("jdoe/tool"));

        assert_eq!(
            got,
            [
                "vault",
                "jdoe/vault",
                "vault",
                "https://github.com/jdoe/vault",
                "globex",
                "billing",
                "globex/billing",
                "billing",
                "https://github.com/globex/billing",
            ]
        );
    }

    #[test]
    fn reads_jira_hosts_and_keys_at_any_level() {
        let config = json!({"repos": {"a": {"project-management": {
            "name": "jira", "project": "OPS", "url": "https://globex.atlassian.net/jira"
        }}}});

        let got = from_trackers(&config);

        assert_eq!(
            got,
            (
                vec!["globex.atlassian.net".to_owned()],
                vec![r"\bOPS-\d+\b".to_owned()]
            )
        );
    }
}
