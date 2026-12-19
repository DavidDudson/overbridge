//! The `lsp:` config section: whether the language server host runs and what bounds it.
//!
//! Off by default. Only the root `config.yml` sets it: the bounds decide how much memory and CPU the daemon spends on
//! servers, and a repo file must not loosen them. Memory, not latency, is the budget: see
//! `docs/spikes/lsp-slice.md` for the measurements.

use std::collections::BTreeMap;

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
    /// The most servers alive at once, across every workspace on the machine. A server only ever starts for a workspace that
    /// opted in (`overbridge lsp enable`); this caps how many of those run together.
    #[schemars(range(min = 1))]
    pub max_servers: u32,
    /// What a call that needs a new server does when `max-servers` are already running.
    pub on_full: OnFull,
    /// How long a server may go without a query before obd stops it and frees its memory.
    pub idle_timeout: Duration,
    /// All servers' build folders together may take this much disk; the quietest workspace's folder goes first.
    pub max_target_size: ByteSize,
    /// A server whose resident memory passes this is stopped (the next query starts it again), so a leak never grows without
    /// bound. A server entry's own `max-rss` replaces it for that language.
    pub max_rss: ByteSize,
    /// How long a call that has to start a server waits for it to be ready before it answers "not ready".
    pub start_wait: Duration,
    /// How long one query to a ready server may take.
    pub query_timeout: Duration,
    /// How often obd looks for files changed behind a server's back (a formatter, a generator, a shell edit, a branch switch)
    /// and tells the server. Zero turns the look off.
    pub watch_interval: Duration,
    /// A project with more watched files than this is not watched: past it a look would cost more than it saves.
    pub watch_max_files: u32,
    /// Folder names the look never enters.
    pub watch_skip: Vec<String>,
    /// When a crashed server is started again and when obd stops trying.
    pub restart: Restart,
    /// Index with a lowered priority and refuse a cold start while `check` jobs saturate the machine.
    pub polite: bool,
    /// The servers, one entry per language. A list in the user's file replaces this one.
    pub servers: Vec<ServerEntry>,
}

/// What happens to a call that needs a new server when the machine-wide cap is reached.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum OnFull {
    /// Refuse the call with a message naming the cap; no running server is touched.
    Refuse,
    /// Stop the least recently used idle server to make room; refuse only when every server is busy.
    EvictIdle,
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
    /// Stop this language's server above this much resident memory; left out, the section's `max-rss` applies.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_rss: Option<ByteSize>,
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
    /// The server sends no status notification: it counts as ready once it has answered `initialize`, and a query that
    /// arrives early waits inside the server until its project has loaded.
    #[serde(default)]
    pub ready_after_handshake: bool,
    /// The `initializationOptions` the server starts with. A string equal to `{target-dir}` becomes the workspace's own build
    /// folder under the daemon's metadata folder, so a server never builds into the worktree.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub init_options: Option<serde_json::Value>,
    /// The language id a document is opened with, by file extension; an extension not listed here opens as `lang`.
    #[serde(default)]
    pub language_ids: BTreeMap<String, String>,
}

impl ServerEntry {
    /// The language id to open `path` with.
    #[must_use]
    pub fn language_id(&self, path: &std::path::Path) -> String {
        path.extension()
            .and_then(|extension| extension.to_str())
            .and_then(|extension| self.language_ids.get(extension))
            .unwrap_or(&self.lang)
            .clone()
    }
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
            max_servers: 2,
            on_full: OnFull::Refuse,
            idle_timeout: Duration::from(Millis::from(180_000)),
            max_target_size: ByteSize::from(Bytes::from(12 * 1024 * 1024 * 1024)),
            max_rss: ByteSize::from(Bytes::from(4 * 1024 * 1024 * 1024)),
            start_wait: Duration::from(Millis::from(5_000)),
            query_timeout: Duration::from(Millis::from(30_000)),
            watch_interval: Duration::from(Millis::from(2_000)),
            watch_max_files: 20_000,
            watch_skip: [
                ".git",
                "target",
                "node_modules",
                "dist",
                "build",
                ".next",
                ".nx",
            ]
            .map(String::from)
            .to_vec(),
            restart: Restart::default(),
            polite: true,
            servers: vec![
                ServerEntry {
                    lang: "rust".into(),
                    max_rss: None,
                    init_options: Some(serde_json::json!({
                        "checkOnSave": false,
                        "cargo": {"targetDir": "{target-dir}"},
                        "files": {"watcher": "server"},
                    })),
                    command: "rust-analyzer".into(),
                    args: Vec::new(),
                    root_markers: vec!["Cargo.toml".into()],
                    extensions: vec!["rs".into()],
                    outermost_root: true,
                    ready_after_handshake: false,
                    language_ids: BTreeMap::new(),
                },
                ServerEntry {
                    lang: "typescript".into(),
                    max_rss: None,
                    // the syntax-only first phase answers references with the definition alone; the full server waits for the project
                    init_options: Some(
                        serde_json::json!({"tsserver": {"useSyntaxServer": "never"}}),
                    ),
                    command: "typescript-language-server".into(),
                    args: vec!["--stdio".into()],
                    root_markers: vec![
                        "tsconfig.json".into(),
                        "jsconfig.json".into(),
                        "package.json".into(),
                    ],
                    extensions: ["ts", "tsx", "mts", "cts", "js", "jsx", "mjs", "cjs"]
                        .map(String::from)
                        .to_vec(),
                    outermost_root: false,
                    ready_after_handshake: true,
                    language_ids: [
                        ("tsx", "typescriptreact"),
                        ("js", "javascript"),
                        ("mjs", "javascript"),
                        ("cjs", "javascript"),
                        ("jsx", "javascriptreact"),
                    ]
                    .map(|(extension, id)| (extension.to_owned(), id.to_owned()))
                    .into(),
                },
            ],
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
    use serde_json::json;

    use super::*;

    #[rstest]
    #[case::rust("/a/lib.rs", Some("rust"))]
    #[case::typescript("/a/index.ts", Some("typescript"))]
    #[case::javascript("/a/index.mjs", Some("typescript"))]
    #[case::unknown("/a/notes.txt", None)]
    #[case::no_extension("/a/Makefile", None)]
    fn a_file_extension_picks_the_server(#[case] path: &str, #[case] want: Option<&str>) {
        let section = LspSection::default();
        let got = section
            .server_for(std::path::Path::new(path))
            .map(|entry| entry.lang.as_str());

        assert_eq!(got, want);
    }

    #[rstest]
    #[case::ts("/a/x.ts", "typescript")]
    #[case::tsx("/a/x.tsx", "typescriptreact")]
    #[case::js("/a/x.js", "javascript")]
    #[case::jsx("/a/x.jsx", "javascriptreact")]
    #[case::rust("/a/x.rs", "rust")]
    fn a_document_is_opened_under_its_language_id(#[case] path: &str, #[case] want: &str) {
        let section = LspSection::default();
        let entry = section
            .server_for(std::path::Path::new(path))
            .expect("a server");

        assert_eq!(entry.language_id(std::path::Path::new(path)), want);
    }

    #[test]
    fn only_typescript_is_ready_once_it_answers_initialize() {
        let section = LspSection::default();

        assert_eq!(
            section
                .servers
                .iter()
                .map(|entry| (entry.lang.as_str(), entry.ready_after_handshake))
                .collect::<Vec<_>>(),
            [("rust", false), ("typescript", true)]
        );
    }

    #[test]
    fn defaults_match_the_spike_numbers() {
        assert_eq!(
            serde_json::to_value(LspSection::default()).unwrap_or_default(),
            json!({
                "enabled": false, "max-servers": 2, "on-full": "refuse", "idle-timeout": "3m", "max-rss": "4GiB", "max-target-size": "12GiB",
                "start-wait": "5s", "query-timeout": "30s", "polite": true,
                "watch-interval": "2s", "watch-max-files": 20000,
                "watch-skip": [".git", "target", "node_modules", "dist", "build", ".next", ".nx"],
                "restart": {"backoff": "2s", "backoff-max": "1m", "give-up-after": 5, "window": "10m"},
                "servers": [{"lang": "rust", "init-options": {"checkOnSave": false,
                    "cargo": {"targetDir": "{target-dir}"}, "files": {"watcher": "server"}},
                    "command": "rust-analyzer", "args": [],
                    "root-markers": ["Cargo.toml"], "extensions": ["rs"], "outermost-root": true,
                    "ready-after-handshake": false, "language-ids": {}},
                    {"lang": "typescript", "init-options": {"tsserver": {"useSyntaxServer": "never"}},
                    "command": "typescript-language-server", "args": ["--stdio"],
                    "root-markers": ["tsconfig.json", "jsconfig.json", "package.json"],
                    "extensions": ["ts", "tsx", "mts", "cts", "js", "jsx", "mjs", "cjs"], "outermost-root": false,
                    "ready-after-handshake": true,
                    "language-ids": {"cjs": "javascript", "js": "javascript", "jsx": "javascriptreact",
                        "mjs": "javascript", "tsx": "typescriptreact"}}],
            })
        );
    }

    #[test]
    fn a_server_entry_may_carry_its_own_memory_cap() {
        let got = LspSection::from_config(&json!({"lsp": {"servers": [
            {"lang": "go", "command": "gopls", "max-rss": "1GiB"}]}}))
        .expect("loads");

        assert_eq!(
            got.server("go")
                .and_then(|entry| entry.max_rss)
                .map(|size| u64::from(size.bytes())),
            Some(1024 * 1024 * 1024)
        );
        assert_eq!(got.server("rust"), None);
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
    #[case::unknown_full_policy(json!({"on-full": "spawn-more"}))]
    #[case::zero_give_up(json!({"restart": {"give-up-after": 0}}))]
    #[case::duplicate_language(json!({"servers": [
        {"lang": "rust", "command": "a"}, {"lang": "rust", "command": "b"}]}))]
    fn a_bad_value_is_refused(#[case] section: serde_json::Value) {
        LspSection::from_config(&json!({"lsp": section})).unwrap_err();
    }
}
