//! What a worktree shows of the providers it uses. It lists files, reads `package.json` and asks git for the
//! origin and `HEAD`; nothing the repo chose runs.

use std::collections::BTreeSet;
use std::io::Read as _;
use std::path::Path;
use std::time::Duration;

use ob_config::{Json, ProviderOverrides, get_config_value};
use ob_provider::{Activation, Evidence, Marker, Overrides, Registry, activate};
use serde::Serialize;

const GIT_LIMIT: Duration = Duration::from_secs(10);
const MANIFEST: &str = "package.json";
const MANIFEST_MAX: u64 = 1 << 20;
const DEPENDENCY_TABLES: [&str; 2] = ["dependencies", "devDependencies"];

/// The evidence the worktree itself holds, for the markers of one registry.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Found {
    files: BTreeSet<&'static str>,
    dependencies: BTreeSet<&'static str>,
    host: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Report {
    pub providers: Vec<Activation>,
    /// Names under `providers` that no provider of the registry has.
    pub unknown: Vec<String>,
}

fn has_file(dir: &Path, glob: &str) -> bool {
    if !glob.contains('*') {
        return dir.join(glob).is_file();
    }

    let (folder, name) = glob.rsplit_once('/').unwrap_or(("", glob));

    std::fs::read_dir(dir.join(folder))
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .any(|entry| {
            entry
                .file_name()
                .to_str()
                .is_some_and(|found| ob_glob::wildcard(name, found))
                && entry.path().is_file()
        })
}

/// Empty when the manifest is missing, too large or not JSON.
fn manifest(dir: &Path) -> Json {
    let path = dir.join(MANIFEST);
    let mut text = String::new();
    // a pipe or a device in the worktree must not be opened
    let read = path.is_file()
        && std::fs::File::open(path)
            .and_then(|file| file.take(MANIFEST_MAX).read_to_string(&mut text))
            .is_ok();

    read.then(|| serde_json::from_str(&text).ok())
        .flatten()
        .unwrap_or_default()
}

/// The host of a remote's URL: `https://host/..`, `ssh://git@host:22/..` or `git@host:..`.
fn host_of(url: &str) -> Option<String> {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let authority = rest.split('/').next()?;
    let host = authority
        .rsplit_once('@')
        .map_or(authority, |(_, host)| host)
        .split(':')
        .next()?;

    (!host.is_empty()).then(|| host.to_ascii_lowercase())
}

fn git(dir: &Path, args: &[&str]) -> Option<String> {
    ob_gitrun::git_text(dir, args, GIT_LIMIT).filter(|text| !text.is_empty())
}

/// The commit checked out in `dir`, the key a caller caches [`gather`] by.
#[must_use]
pub fn head(dir: &Path) -> Option<String> {
    git(dir, &["rev-parse", "HEAD"])
}

#[must_use]
pub fn gather(registry: Registry, dir: &Path) -> Found {
    let markers = || {
        registry
            .providers()
            .iter()
            .flat_map(|provider| provider.detect.iter().copied())
    };
    let manifest = manifest(dir);
    let files = markers()
        .filter_map(|marker| match marker {
            Marker::File(glob) => has_file(dir, glob).then_some(glob),
            Marker::Dependency(_)
            | Marker::RemoteHost(_)
            | Marker::ConfigKey(_)
            | Marker::BotLogin(_)
            | Marker::Setting(..) => None,
        })
        .collect();
    let dependencies = markers()
        .filter_map(|marker| match marker {
            Marker::Dependency(name) => DEPENDENCY_TABLES
                .iter()
                .any(|table| {
                    manifest
                        .get(table)
                        .and_then(|table| table.get(name))
                        .is_some()
                })
                .then_some(name),
            Marker::File(_)
            | Marker::RemoteHost(_)
            | Marker::ConfigKey(_)
            | Marker::BotLogin(_)
            | Marker::Setting(..) => None,
        })
        .collect();
    let host = git(dir, &["config", "--get", "remote.origin.url"]).and_then(|url| host_of(&url));

    Found {
        files,
        dependencies,
        host,
    }
}

struct Project<'a> {
    found: &'a Found,
    settings: Vec<(&'static str, String)>,
}

impl Evidence for Project<'_> {
    fn has_file(&self, glob: &str) -> bool {
        self.found.files.contains(glob)
    }

    fn has_dependency(&self, name: &str) -> bool {
        self.found.dependencies.contains(name)
    }

    fn has_remote_host(&self, host: &str) -> bool {
        self.found.host.as_deref() == Some(host)
    }

    fn setting(&self, key: &str) -> Option<&str> {
        self.settings
            .iter()
            .find(|(name, _)| *name == key)
            .map(|(_, value)| value.as_str())
    }
}

/// Config is read fresh each time, so only [`Found`] is worth caching.
#[must_use]
pub fn report(
    registry: Registry,
    found: &Found,
    config: &Json,
    overrides: &ProviderOverrides,
) -> Report {
    let settings = registry
        .providers()
        .iter()
        .flat_map(|provider| provider.detect.iter())
        .filter_map(|marker| match *marker {
            Marker::ConfigKey(key) | Marker::Setting(key, _) => {
                let value = get_config_value(config, key)?;
                let text = value
                    .as_str()
                    .map_or_else(|| value.to_string(), str::to_owned);

                Some((key, text))
            }
            Marker::File(_)
            | Marker::Dependency(_)
            | Marker::RemoteHost(_)
            | Marker::BotLogin(_) => None,
        })
        .collect();
    let unknown = overrides
        .root
        .keys()
        .chain(overrides.repo.keys())
        .filter(|name| {
            !registry
                .providers()
                .iter()
                .any(|provider| provider.id == *name)
        })
        .cloned()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let overrides = Overrides {
        root: overrides.root.clone(),
        repo: overrides.repo.clone(),
    };

    Report {
        providers: activate(registry, &Project { found, settings }, &overrides).collect(),
        unknown,
    }
}

#[cfg(test)]
mod tests {
    use ob_provider::{Facts, Kind, Provider};

    use super::*;

    const PROVIDERS: &[Provider] = &[Provider {
        id: "p",
        kind: Kind::Monorepo,
        detect: &[
            Marker::File("tool.json"),
            Marker::File("ci/*.yml"),
            Marker::Dependency("tool"),
        ],
        requires: &[],
        section: None,
        facts: Facts::NONE,
    }];

    #[test]
    fn a_worktree_shows_a_file_a_glob_and_a_dependency() -> std::io::Result<()> {
        let dir = tempfile::tempdir()?;
        let at = dir.path();

        std::fs::create_dir_all(at.join("ci"))?;
        std::fs::write(at.join("ci/build.yml"), "")?;
        std::fs::write(at.join(MANIFEST), r#"{"devDependencies":{"tool":"1"}}"#)?;

        let found = gather(Registry::new(PROVIDERS), at);

        assert_eq!(
            (found.files, found.dependencies),
            (BTreeSet::from(["ci/*.yml"]), BTreeSet::from(["tool"]))
        );

        Ok(())
    }

    #[test]
    fn the_host_of_every_remote_url_shape() {
        let cases = [
            ("https://Example.com/o/r.git", Some("example.com")),
            ("ssh://git@example.com:22/o/r", Some("example.com")),
            ("git@example.com:o/r.git", Some("example.com")),
            ("", None),
        ];

        for (url, want) in cases {
            assert_eq!(host_of(url).as_deref(), want, "{url}");
        }
    }
}
