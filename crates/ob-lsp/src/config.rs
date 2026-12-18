//! The `lsp:` config section: whether the language server host runs and what bounds it.
//!
//! Off by default. Only the root `config.yml` sets it: the bounds decide how much memory and CPU the daemon spends on
//! servers, and a repo file must not loosen them. The numbers come from `docs/spikes/lsp-slice.md`: one rust-analyzer
//! on this workspace is about 1.45 GiB resident and flat when idle, so memory, not latency, is the budget.

use ob_section::{Reload, Scope, Section, SectionError};
use ob_units::{ByteSize, Bytes, Duration, Millis};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// The language server host.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case", deny_unknown_fields, default)]
pub struct LspSection {
    /// Whether obd hosts language servers at all. Off by default.
    pub enabled: bool,
    /// The most servers alive at once, across every worktree. The least recently used idle one makes room for a new one.
    #[schemars(range(min = 1))]
    pub max_servers: u32,
    /// How long a server may go without a query before obd stops it.
    pub idle_timeout: Duration,
    /// All servers' build folders together may take this much disk; the quietest workspace's folder goes first.
    pub max_target_size: ByteSize,
    /// A server whose resident memory passes this is restarted, so a leak never grows without bound.
    pub max_rss: ByteSize,
    /// How long a call that has to start a server waits for it to be ready before it answers "not ready".
    pub start_wait: Duration,
    /// How long one query to a ready server may take.
    pub query_timeout: Duration,
    /// When a crashed server is started again and when obd stops trying.
    pub restart: Restart,
    /// Index with a lowered priority and refuse a cold start while `check` jobs saturate the machine.
    pub polite: bool,
    /// The servers, one entry per language. A list in the user's file replaces this one.
    pub servers: Vec<ServerEntry>,
}

/// The restart policy of a crashed server.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case", deny_unknown_fields, default)]
pub struct Restart {
    /// The wait before the first restart; it doubles after each crash.
    pub backoff: Duration,
    /// The longest wait between restarts.
    pub backoff_max: Duration,
    /// Crashes inside `window` after which the server stays failed and calls answer "unavailable".
    #[schemars(range(min = 1))]
    pub give_up_after: u32,
    /// How far back a crash counts toward `give-up-after`.
    pub window: Duration,
}

/// One language server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub struct ServerEntry {
    /// The language name a query names.
    pub lang: String,
    /// The program to run, found on `PATH`.
    pub command: String,
    /// Its arguments.
    #[serde(default)]
    pub args: Vec<String>,
    /// File names whose nearest ancestor folder is the server's project root.
    #[serde(default)]
    pub root_markers: Vec<String>,
    /// The file extensions this server answers for, without the dot.
    #[serde(default)]
    pub extensions: Vec<String>,
    /// Take the outermost folder under the worktree that holds a root marker (a Cargo workspace root) instead of the nearest.
    #[serde(default)]
    pub outermost_root: bool,
}

impl Default for Restart {
    fn default() -> Self {
        Self {
            backoff: Duration::from(Millis::from(2_000)),
            backoff_max: Duration::from(Millis::from(60_000)),
            give_up_after: 5,
            window: Duration::from(Millis::from(600_000)),
        }
    }
}

impl Default for LspSection {
    fn default() -> Self {
        Self {
            enabled: false,
            max_servers: 3,
            idle_timeout: Duration::from(Millis::from(600_000)),
            max_target_size: ByteSize::from(Bytes::from(12 * 1024 * 1024 * 1024)),
            max_rss: ByteSize::from(Bytes::from(3 * 1024 * 1024 * 1024)),
            start_wait: Duration::from(Millis::from(5_000)),
            query_timeout: Duration::from(Millis::from(30_000)),
            restart: Restart::default(),
            polite: true,
            servers: vec![ServerEntry {
                lang: "rust".into(),
                command: "rust-analyzer".into(),
                args: Vec::new(),
                root_markers: vec!["Cargo.toml".into()],
                extensions: vec!["rs".into()],
                outermost_root: true,
            }],
        }
    }
}

impl Section for LspSection {
    const NAME: &'static str = "lsp";
    const RELOAD: Reload = Reload::Restart;
    const SCOPE: Scope = Scope::Root;
    const ENV: bool = false;
}

impl LspSection {
    /// This section from the root config's top-level mapping; the defaults when it is absent.
    ///
    /// # Errors
    /// The value does not fit: an unknown key, a wrong type, a bad unit, a count below 1 or two servers for one language.
    pub fn from_config(root: &serde_json::Value) -> Result<Self, SectionError> {
        let section = <Self as Section>::load(root)?;
        let refuse = |message: String| Err(SectionError::new("lsp", message));

        if section.max_servers == 0 {
            return refuse("max-servers: must be at least 1".into());
        }
        if section.restart.give_up_after == 0 {
            return refuse("restart.give-up-after: must be at least 1".into());
        }
        let mut seen = std::collections::BTreeSet::new();
        if let Some(entry) = section
            .servers
            .iter()
            .find(|entry| !seen.insert(entry.lang.as_str()))
        {
            return refuse(format!("servers: language {} appears twice", entry.lang));
        }

        Ok(section)
    }

    /// The entry whose `extensions` list the extension of `path`.
    #[must_use]
    pub fn server_for(&self, path: &std::path::Path) -> Option<&ServerEntry> {
        let extension = path.extension()?.to_str()?;

        self.servers
            .iter()
            .find(|entry| entry.extensions.iter().any(|item| item == extension))
    }

    /// The entry for a language.
    #[must_use]
    pub fn server(&self, lang: &str) -> Option<&ServerEntry> {
        self.servers.iter().find(|entry| entry.lang == lang)
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    #[test]
    fn a_file_extension_picks_the_server() {
        let section = LspSection::default();
        let pick = |path: &str| {
            section
                .server_for(std::path::Path::new(path))
                .map(|entry| entry.lang.clone())
        };

        assert_eq!(pick("/a/lib.rs"), Some("rust".to_owned()));
        assert_eq!(pick("/a/notes.txt"), None);
        assert_eq!(pick("/a/Makefile"), None);
    }
    use serde_json::json;

    use super::*;

    #[test]
    fn defaults_match_the_spike_numbers() {
        assert_eq!(
            serde_json::to_value(LspSection::default()).unwrap_or_default(),
            json!({
                "enabled": false, "max-servers": 3, "idle-timeout": "10m", "max-rss": "3GiB", "max-target-size": "12GiB",
                "start-wait": "5s", "query-timeout": "30s", "polite": true,
                "restart": {"backoff": "2s", "backoff-max": "1m", "give-up-after": 5, "window": "10m"},
                "servers": [{"lang": "rust", "command": "rust-analyzer", "args": [],
                    "root-markers": ["Cargo.toml"], "extensions": ["rs"], "outermost-root": true}],
            })
        );
    }

    #[test]
    fn a_set_key_overrides_one_default_only() {
        let got = LspSection::from_config(&json!({"lsp": {"enabled": true, "max-servers": 2}}))
            .expect("loads");

        assert!(got.enabled);
        assert_eq!(got.max_servers, 2);
        assert_eq!(got.idle_timeout, LspSection::default().idle_timeout);
    }

    #[rstest]
    #[case::unknown_key(json!({"enabld": true}))]
    #[case::bare_number(json!({"idle-timeout": 600}))]
    #[case::zero_servers(json!({"max-servers": 0}))]
    #[case::zero_give_up(json!({"restart": {"give-up-after": 0}}))]
    #[case::duplicate_language(json!({"servers": [
        {"lang": "rust", "command": "a"}, {"lang": "rust", "command": "b"}]}))]
    fn a_bad_value_is_refused(#[case] section: serde_json::Value) {
        LspSection::from_config(&json!({"lsp": section})).unwrap_err();
    }
}
