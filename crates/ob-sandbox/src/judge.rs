//! Judging an access against the rules: the first matching rule decides, then the built-in policy.

use crate::access::{Access, Ctx};
use crate::config::{Action, Kind, Mode, SandboxSection};

/// What the policy says about an access.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Verdict {
    Allow,
    /// The human would be asked.
    WouldPrompt,
    /// The access would be refused.
    WouldBlock,
}

impl Verdict {
    /// The name events use.
    #[must_use]
    pub(crate) const fn name(self) -> &'static str {
        match self {
            Self::Allow => "allow",
            Self::WouldPrompt => "would-prompt",
            Self::WouldBlock => "would-block",
        }
    }
}

/// A verdict and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Judgement {
    pub(crate) verdict: Verdict,
    /// The rule that decided: a configured rule's id or a built-in one's name.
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

/// `*` matches any run of characters; everything else matches itself.
fn glob(pattern: &str, text: &str) -> bool {
    let mut parts = pattern.split('*');
    let Some(first) = parts.next() else {
        return false;
    };
    let Some(mut rest) = text.strip_prefix(first) else {
        return false;
    };
    let mut tail: Vec<&str> = parts.collect();
    let Some(last) = tail.pop() else {
        return rest.is_empty();
    };

    for part in tail {
        let Some(at) = rest.find(part) else {
            return false;
        };

        rest = rest.get(at.saturating_add(part.len())..).unwrap_or("");
    }

    rest.ends_with(last)
}

fn expand(pattern: &str, home: &str) -> String {
    pattern.strip_prefix("~/").map_or_else(
        || pattern.to_owned(),
        |rest| format!("{}/{rest}", home.trim_end_matches('/')),
    )
}

/// Whether `pattern` covers the target: the whole target, its host without the port, or (for a path) a folder above it.
fn covers(kind: Kind, pattern: &str, target: &str, home: &str) -> bool {
    match kind {
        Kind::Fs => {
            let pattern = expand(pattern, home);

            glob(&pattern, target)
                || target.starts_with(&format!("{}/", pattern.trim_end_matches('/')))
        }
        Kind::Net | Kind::Localhost => {
            glob(pattern, target)
                || target
                    .rsplit_once(':')
                    .is_some_and(|(host, _)| glob(pattern, host))
        }
        Kind::Exec | Kind::Tool => glob(pattern, target),
    }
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
        Kind::Tool => verdict("tool", Verdict::WouldPrompt, "a tool outside overbridge"),
    }
}

/// The judgement for `access`, or `None` when the sandbox is off for it.
#[must_use]
pub(crate) fn judge(cfg: &SandboxSection, access: &Access, ctx: &Ctx<'_>) -> Option<Judgement> {
    if cfg.mode == Mode::Off {
        return None;
    }

    for rule in &cfg.rules {
        if rule.kind != access.kind
            || rule.mode.unwrap_or(cfg.mode) == Mode::Off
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
        root: "/w",
        ws: "ws1",
        home: "/home/u",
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

    #[test]
    fn a_sandbox_that_is_off_judges_nothing() {
        assert_eq!(
            judge(
                &SandboxSection::default(),
                &access(Kind::Net, "example.com"),
                &CTX
            ),
            None
        );
    }
}
