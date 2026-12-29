//! The `sandbox:` config section (root `config.yml` only): the policy evaluated in observe mode.

use ob_section::{Reload, Scope, Section};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Whether the policy is evaluated.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum Mode {
    /// Nothing is evaluated or recorded.
    Off,
    /// Each access is judged and the ones that would prompt or block are recorded; no call is changed.
    #[default]
    Observe,
}

/// What a rule or access is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    /// A host outside this machine.
    Net,
    /// A port on this machine.
    Localhost,
    /// A path.
    Fs,
    /// A program run outside overbridge.
    Exec,
    /// A tool outside overbridge's own (an MCP server).
    Tool,
}

impl Kind {
    /// The name events and filters use.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Net => "net",
            Self::Localhost => "localhost",
            Self::Fs => "fs",
            Self::Exec => "exec",
            Self::Tool => "tool",
        }
    }
}

/// What a matching rule says should happen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum Action {
    /// Nothing happens.
    Allow,
    /// The human is asked (recorded as would-prompt).
    Prompt,
    /// The access is refused (recorded as would-block).
    Block,
}

/// One rule: the first whose kind and pattern match an access decides it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub struct Rule {
    /// Names the rule in events.
    pub id: String,
    /// What the rule is about.
    pub kind: Kind,
    /// Patterns for the target: a host (`*.github.com`), `host:port`, a path (`~/.cache/*`) or a program name. `*` matches any run of characters.
    #[serde(rename = "match")]
    pub matches: Vec<String>,
    /// Limits the rule to accesses these programs make (`gh`, `python*`); any caller when empty.
    #[serde(default)]
    pub programs: Vec<String>,
    /// What it decides.
    pub action: Action,
    /// This rule's own mode; the section's when unset. `off` leaves the rule out.
    #[serde(default)]
    pub mode: Option<Mode>,
    /// Why, shown with the event.
    #[serde(default)]
    pub reason: Option<String>,
}

/// The sandbox policy.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case", deny_unknown_fields, default)]
pub struct SandboxSection {
    /// `off` or `observe`.
    pub mode: Mode,
    /// Local ports of the internal web server and workspace apps, the only ones allowed on localhost: `"47821"` or `"3000-3999"`.
    pub web_ports: Vec<String>,
    /// Programs that run without a prompt.
    pub allow_exec: Vec<String>,
    /// Paths a workspace may use besides its own folder and scratch folder; a leading `~/` is the home folder.
    pub allow_paths: Vec<String>,
    /// MCP servers whose tools pass. `claude-in-chrome` is recorded as would-block unless listed here.
    pub allow_mcp: Vec<String>,
    /// Keep allowed accesses too, so the Stats counts show the share that passes.
    pub log_allowed: bool,
    /// Rules tried before the built-in ones.
    pub rules: Vec<Rule>,
}

impl Default for SandboxSection {
    fn default() -> Self {
        Self {
            mode: Mode::Observe,
            web_ports: vec!["47821".to_owned()],
            allow_exec: [
                "overbridge",
                "ob",
                "cd",
                "echo",
                "printf",
                "pwd",
                "true",
                "false",
                "test",
                "[",
                "export",
                "set",
                "unset",
                "read",
                "ls",
                "cat",
                "head",
                "tail",
                "wc",
                "sort",
                "uniq",
                "cut",
                "tr",
                "diff",
                "rg",
                "grep",
                "fd",
                "find",
                "jq",
                "git",
                "gh",
                "date",
                "basename",
                "dirname",
                "stat",
                "file",
                "which",
                "sleep",
            ]
            .map(str::to_owned)
            .to_vec(),
            allow_paths: [
                "/nix/store",
                "/dev/null",
                "/dev/stdin",
                "/dev/stdout",
                "/dev/stderr",
                "/proc/self",
            ]
            .map(str::to_owned)
            .to_vec(),
            allow_mcp: Vec::new(),
            log_allowed: false,
            rules: Vec::new(),
        }
    }
}

impl Section for SandboxSection {
    const NAME: &'static str = "sandbox";
    const RELOAD: Reload = Reload::Hot;
    const SCOPE: Scope = Scope::Root;
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use serde_json::json;

    use super::*;

    #[test]
    fn an_empty_config_observes() {
        let section = SandboxSection::load(&json!({})).unwrap();

        assert_eq!(section.mode, Mode::Observe);
        assert_eq!(section.web_ports, ["47821"]);
        assert_eq!(section.allow_mcp, Vec::<String>::new());
    }

    #[test]
    fn a_rule_reads_its_match_key_and_rejects_unknown_keys() {
        let good = json!({ "sandbox": { "mode": "observe", "rules": [
            { "id": "gh", "kind": "net", "match": ["api.github.com"], "action": "allow" }
        ] } });
        let section = SandboxSection::load(&good).unwrap();

        assert_eq!(section.mode, Mode::Observe);
        assert_eq!(
            section.rules.first().map(|rule| rule.matches.clone()),
            Some(vec!["api.github.com".to_owned()])
        );
        SandboxSection::load(&json!({ "sandbox": { "mode": "enforce" } })).unwrap_err();
        SandboxSection::load(&json!({ "sandbox": { "nope": 1 } })).unwrap_err();
    }
}
