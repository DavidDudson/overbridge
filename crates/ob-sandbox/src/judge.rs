//! The first matching rule decides, then the built-in policy.

use ob_glob::wildcard;

use crate::access::{Access, Ctx};
use crate::config::{Action, Kind, Mode, SandboxSection};

const BLOCKED_MCP: [&str; 1] = ["claude-in-chrome"];

fn mcp_server(target: &str) -> Option<&str> {
    Some(target.strip_prefix("mcp__")?.split_once("__")?.0)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Verdict {
    Allow,
    WouldPrompt,
    WouldBlock,
}

impl Verdict {
    #[must_use]
    pub(crate) const fn name(self) -> &'static str {
        match self {
            Self::Allow => "allow",
            Self::WouldPrompt => "would-prompt",
            Self::WouldBlock => "would-block",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Judgement {
    pub(crate) verdict: Verdict,
    /// A configured rule's id or a built-in one's name.
    pub(crate) rule: String,
    pub(crate) reason: String,
}

fn verdict(rule: &str, verdict: Verdict, reason: &str) -> Judgement {
    Judgement {
        verdict,
        rule: rule.to_owned(),
        reason: reason.to_owned(),
    }
}

fn expand(pattern: &str, home: &str) -> String {
    pattern.strip_prefix("~/").map_or_else(
        || pattern.to_owned(),
        |rest| format!("{}/{rest}", home.trim_end_matches('/')),
    )
}

/// Whether `pattern` covers the whole target, its host without the port, or (for a path) a folder above it.
fn covers(kind: Kind, pattern: &str, target: &str, home: &str) -> bool {
    match kind {
        Kind::Fs => {
            let pattern = expand(pattern, home);

            wildcard(&pattern, target)
                || target.starts_with(&format!("{}/", pattern.trim_end_matches('/')))
        }
        Kind::Net | Kind::Localhost => {
            wildcard(pattern, target)
                || target
                    .rsplit_once(':')
                    .is_some_and(|(host, _)| wildcard(pattern, host))
        }
        Kind::Exec | Kind::Tool => wildcard(pattern, target),
    }
}

/// Whether a rule limited to `programs` applies to what `program` reaches.
fn called_by(programs: &[String], program: Option<&str>) -> bool {
    programs.is_empty()
        || program.is_some_and(|name| programs.iter().any(|pattern| wildcard(pattern, name)))
}

fn port_of(target: &str) -> Option<u16> {
    target.rsplit_once(':')?.1.parse().ok()
}

fn in_ports(ports: &[String], port: u16) -> bool {
    ports.iter().any(|spec| match spec.split_once('-') {
        Some((low, high)) => matches!((low.trim().parse::<u16>(), high.trim().parse::<u16>()), (Ok(low), Ok(high)) if (low..=high).contains(&port)),
        None => spec.trim().parse::<u16>() == Ok(port),
    })
}

fn path_allowed(cfg: &SandboxSection, path: &str, ctx: &Ctx<'_>) -> bool {
    let own = [ctx.ws_dir(), ctx.scratch()];

    own.iter()
        .chain(
            &cfg.allow_paths
                .iter()
                .map(|path| expand(path, ctx.home))
                .collect::<Vec<_>>(),
        )
        .any(|base| path == base || path.starts_with(&format!("{}/", base.trim_end_matches('/'))))
}

/// `<project>/<session>/tool-results` or below: the transcripts beside it are not covered.
fn own_tool_result(path: &str, projects: &[String]) -> bool {
    projects
        .iter()
        .filter_map(|project| path.strip_prefix(project)?.strip_prefix('/'))
        .any(|rest| rest.split('/').nth(1) == Some("tool-results"))
}

fn builtin(cfg: &SandboxSection, access: &Access, ctx: &Ctx<'_>) -> Judgement {
    let target = access.target.as_str();

    match access.kind {
        Kind::Localhost => match port_of(target) {
            Some(port) if in_ports(&cfg.web_ports, port) => {
                verdict("web-server", Verdict::Allow, "the internal web server")
            }
            _ => verdict(
                "localhost",
                Verdict::WouldPrompt,
                "only the internal web server may use localhost",
            ),
        },
        Kind::Exec if cfg.allow_exec.iter().any(|name| name == target) => {
            verdict("exec-allowed", Verdict::Allow, "an allowed program")
        }
        Kind::Exec => verdict(
            "exec",
            Verdict::WouldPrompt,
            "a program outside overbridge and the allow-exec list",
        ),
        Kind::Fs if own_tool_result(target, ctx.projects) => verdict(
            "tool-results",
            Verdict::Allow,
            "the workspace's own saved tool results",
        ),
        Kind::Fs if path_allowed(cfg, target, ctx) => verdict(
            "fs-allowed",
            Verdict::Allow,
            "inside the workspace or an allowed path",
        ),
        Kind::Fs => verdict("fs", Verdict::WouldPrompt, "a path outside the workspace"),
        Kind::Net => verdict(
            "net",
            Verdict::WouldPrompt,
            "network access outside overbridge",
        ),
        Kind::Tool
            if mcp_server(target)
                .is_some_and(|server| cfg.allow_mcp.iter().any(|name| name == server)) =>
        {
            verdict("mcp-allowed", Verdict::Allow, "an allowed MCP server")
        }
        Kind::Tool if mcp_server(target).is_some_and(|server| BLOCKED_MCP.contains(&server)) => {
            verdict(
                "mcp-off",
                Verdict::WouldBlock,
                "an MCP server that is off unless sandbox.allow-mcp lists it",
            )
        }
        Kind::Tool => verdict("tool", Verdict::WouldPrompt, "a tool outside overbridge"),
    }
}

/// None when the sandbox is off for it.
#[must_use]
pub(crate) fn judge(cfg: &SandboxSection, access: &Access, ctx: &Ctx<'_>) -> Option<Judgement> {
    if cfg.mode == Mode::Off {
        return None;
    }

    for rule in &cfg.rules {
        if rule.kind != access.kind
            || rule.mode.unwrap_or(cfg.mode) == Mode::Off
            || !called_by(&rule.programs, access.program.as_deref())
            || !rule
                .matches
                .iter()
                .any(|pattern| covers(rule.kind, pattern, &access.target, ctx.home))
        {
            continue;
        }

        let (outcome, said) = match rule.action {
            Action::Allow => (Verdict::Allow, "allowed by rule"),
            Action::Prompt => (Verdict::WouldPrompt, "rule asks the human"),
            Action::Block => (Verdict::WouldBlock, "rule refuses"),
        };

        return Some(verdict(
            &rule.id,
            outcome,
            rule.reason.as_deref().unwrap_or(said),
        ));
    }

    Some(builtin(cfg, access, ctx))
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;
    use crate::config::Rule;

    const CTX: Ctx<'static> = Ctx {
        vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
        root: "/w",
        ws: "ws1",
        home: "/home/u",
        projects: &[],
    };

    fn on() -> SandboxSection {
        SandboxSection {
            mode: Mode::Observe,
            ..SandboxSection::default()
        }
    }

    fn access(kind: Kind, target: &str) -> Access {
        Access {
            kind,
            target: target.to_owned(),
            program: None,
        }
    }

    fn rule(id: &str, kind: Kind, pattern: &str, action: Action) -> Rule {
        Rule {
            id: id.to_owned(),
            kind,
            matches: vec![pattern.to_owned()],
            programs: Vec::new(),
            action,
            mode: None,
            reason: None,
        }
    }

    #[rstest]
    #[case(Kind::Localhost, "localhost:47821", "web-server", Verdict::Allow)]
    #[case(Kind::Localhost, "127.0.0.1:5432", "localhost", Verdict::WouldPrompt)]
    #[case(Kind::Exec, "git", "exec-allowed", Verdict::Allow)]
    #[case(Kind::Exec, "python3", "exec", Verdict::WouldPrompt)]
    #[case(Kind::Exec, "awk", "exec", Verdict::WouldPrompt)]
    #[case(Kind::Fs, "/w/ws1/repo/a.ts", "fs-allowed", Verdict::Allow)]
    #[case(Kind::Fs, "/w/ws10/a.ts", "fs", Verdict::WouldPrompt)]
    #[case(Kind::Fs, "/nix/store/abc/bin/x", "fs-allowed", Verdict::Allow)]
    #[case(Kind::Fs, "/home/u/.ssh/id_rsa", "fs", Verdict::WouldPrompt)]
    #[case(Kind::Net, "example.com", "net", Verdict::WouldPrompt)]
    fn the_built_in_policy_allows_only_the_web_server_the_workspace_and_listed_programs(
        #[case] kind: Kind,
        #[case] target: &str,
        #[case] rule_id: &str,
        #[case] want: Verdict,
    ) {
        let got = judge(&on(), &access(kind, target), &CTX).unwrap();

        assert_eq!((got.rule.as_str(), got.verdict), (rule_id, want));
    }

    #[rstest]
    #[case("", "", true)]
    #[case("", "a", false)]
    #[case("git", "git", true)]
    #[case("git", "gitk", false)]
    #[case("*", "", true)]
    #[case("**", "a/b", true)]
    #[case("**/x", "x", false)]
    #[case("**/x", "a/b/x", true)]
    #[case("a/**", "a", false)]
    #[case("a/**", "a/", true)]
    #[case("a/**/b", "a/b", false)]
    #[case("a/**/b", "a/c/d/b", true)]
    #[case("a*a", "a", false)]
    #[case("a*c*e", "abcde", true)]
    #[case("*.github.com", "api.github.com", true)]
    #[case("*.github.com", "github.com", false)]
    #[case("a?c", "abc", false)]
    #[case("[ab]*", "[ab]c", true)]
    #[case("{a,b}", "a", false)]
    #[case("{a,b}", "{a,b}", true)]
    #[case("x{*", "x{y", true)]
    #[case("a\\*", "a\\b", true)]
    #[case("Git", "git", false)]
    #[case("*é*", "café/x", true)]
    fn a_star_is_the_only_wildcard(#[case] pattern: &str, #[case] text: &str, #[case] want: bool) {
        assert_eq!(wildcard(pattern, text), want);
    }

    #[rstest]
    #[case("/c/projects/-w-ws1/s1/tool-results", "tool-results")]
    #[case("/c/projects/-w-ws1/s1/tool-results/a.txt", "tool-results")]
    #[case("/c/projects/-w-ws1/*/tool-results/a.txt", "tool-results")]
    #[case("/c/projects/-w-ws1/s1.jsonl", "fs")]
    #[case("/c/projects/-w-ws1/s1", "fs")]
    #[case("/c/projects/-w-ws1/tool-results/a.txt", "fs")]
    #[case("/c/projects/-w-ws1/s1/subagents/tool-results", "fs")]
    #[case("/c/projects/-w-ws1-other/s1/tool-results/a.txt", "fs")]
    #[case("/c/projects/*/s1/tool-results/a.txt", "fs")]
    fn only_the_own_projects_tool_results_are_allowed(#[case] target: &str, #[case] rule_id: &str) {
        let projects = ["/c/projects/-w-ws1".to_owned()];
        let ctx = Ctx {
            vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
            projects: &projects,
            ..CTX
        };
        let got = judge(&on(), &access(Kind::Fs, target), &ctx).unwrap();

        assert_eq!(got.rule, rule_id);
    }

    #[rstest]
    #[case::chrome_unlisted(&[], "mcp__claude-in-chrome__navigate", "mcp-off", Verdict::WouldBlock)]
    #[case::chrome_listed(&["claude-in-chrome"], "mcp__claude-in-chrome__navigate", "mcp-allowed", Verdict::Allow)]
    #[case::other_listed(&["easel"], "mcp__easel__chart", "mcp-allowed", Verdict::Allow)]
    #[case::other_unlisted(&[], "mcp__easel__chart", "tool", Verdict::WouldPrompt)]
    fn mcp_tools_follow_allow_mcp(
        #[case] allowed: &[&str],
        #[case] target: &str,
        #[case] rule_id: &str,
        #[case] want: Verdict,
    ) {
        let cfg = SandboxSection {
            allow_mcp: allowed.iter().map(ToString::to_string).collect(),
            ..on()
        };
        let got = judge(&cfg, &access(Kind::Tool, target), &CTX).unwrap();

        assert_eq!((got.rule.as_str(), got.verdict), (rule_id, want));
    }

    #[test]
    fn web_ports_accept_ranges() {
        let cfg = SandboxSection {
            web_ports: vec!["3000-3999".to_owned()],
            ..on()
        };

        assert_eq!(
            judge(&cfg, &access(Kind::Localhost, "localhost:3001"), &CTX)
                .unwrap()
                .verdict,
            Verdict::Allow
        );
        assert_eq!(
            judge(&cfg, &access(Kind::Localhost, "localhost:4000"), &CTX)
                .unwrap()
                .verdict,
            Verdict::WouldPrompt
        );
    }

    #[test]
    fn the_first_matching_rule_wins_and_a_rule_can_be_switched_off() {
        let mut off = rule("quiet", Kind::Net, "*.github.com", Action::Allow);

        off.mode = Some(Mode::Off);

        let cfg = SandboxSection {
            rules: vec![
                off,
                rule("block-evil", Kind::Net, "evil.test", Action::Block),
                rule("gh", Kind::Net, "*.github.com", Action::Allow),
                rule("home-cache", Kind::Fs, "~/.cache", Action::Prompt),
            ],
            ..on()
        };
        let verdicts: Vec<(String, Verdict)> = [
            access(Kind::Net, "evil.test:443"),
            access(Kind::Net, "api.github.com"),
            access(Kind::Fs, "/home/u/.cache/x/y"),
        ]
        .iter()
        .map(|each| judge(&cfg, each, &CTX).unwrap())
        .map(|each| (each.rule, each.verdict))
        .collect();

        assert_eq!(
            verdicts,
            vec![
                ("block-evil".to_owned(), Verdict::WouldBlock),
                ("gh".to_owned(), Verdict::Allow),
                ("home-cache".to_owned(), Verdict::WouldPrompt),
            ]
        );
    }

    #[rstest]
    #[case(Some("gh"), "gh-api")]
    #[case(Some("curl"), "net")]
    #[case(None, "net")]
    fn a_rule_limited_to_programs_matches_only_their_calls(
        #[case] program: Option<&str>,
        #[case] rule_id: &str,
    ) {
        let cfg = SandboxSection {
            rules: vec![Rule {
                programs: vec!["g?".to_owned(), "gh*".to_owned()],
                ..rule("gh-api", Kind::Net, "api.github.com", Action::Allow)
            }],
            ..on()
        };
        let call = Access {
            program: program.map(str::to_owned),
            ..access(Kind::Net, "api.github.com")
        };

        assert_eq!(judge(&cfg, &call, &CTX).unwrap().rule, rule_id);
    }

    #[test]
    fn a_sandbox_that_is_off_judges_nothing() {
        assert_eq!(
            judge(
                &SandboxSection {
                    mode: Mode::Off,
                    ..SandboxSection::default()
                },
                &access(Kind::Net, "example.com"),
                &CTX
            ),
            None
        );
    }
}
