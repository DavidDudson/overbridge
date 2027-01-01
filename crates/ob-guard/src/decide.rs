//! The guard's decision for a call.

use ob_proto::state_view::{self, StateError, Workspaces};
use ob_shellview::Vocabulary;
use std::path::{Path, PathBuf};

use ob_proto::hook;
use ob_provider::Registry;

use crate::config;
use crate::local_dirs::LocalAccess;
use crate::orchestrator::{self, OrchCtx};
use crate::rm_allow;
use crate::scope::{Vars, facts, mcp_loaded, root_of, workspace_of};
use crate::tools::{Ctx, GhNudge, NativeMode, Setting, Verdict, check};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Decision {
    /// `None` outside every workspace.
    pub ws: Option<String>,
    pub verdict: Verdict,
    /// The orchestrator's own `overbridge rm <ws>` that is safe to run without a prompt.
    pub allow_rm: Option<String>,
}

fn orchestrator_native(
    cfg: &Result<config::Config, config::LoadError>,
) -> (NativeMode, Vec<String>) {
    cfg.as_ref().map_or((NativeMode::Off, Vec::new()), |ch| {
        (ch.native, ch.native_allow.clone())
    })
}

fn safe_rm_target(input: &hook::Input, root: &Path, meta: &Path) -> Option<String> {
    let tool = input.tool_name.as_deref().unwrap_or_default();
    let target = if tool == "Bash" {
        rm_allow::target_of_command(
            input
                .tool_input
                .as_ref()
                .and_then(|text| text.get("command"))
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default(),
        )
    } else {
        rm_allow::target_of_tool(tool, input.tool_input.as_ref())
    };

    target.filter(|ws| rm_allow::verdict(root, meta, ws).is_ok())
}

/// The first thing in `state.json` that cannot be read, in any workspace's claims.
fn damage(meta: &Path) -> Option<StateError> {
    let whole = || -> Result<(), StateError> {
        let Some(state) = state_view::read(std::fs::read_to_string(meta.join("state.json")))?
        else {
            return Ok(());
        };

        let workspaces = Workspaces::of(&state)?;

        workspaces.fields().keys().try_for_each(|name| {
            workspaces
                .record(name)?
                .map_or(Ok(()), |record| record.claims().map(drop))
        })
    };

    whole().err()
}

/// `verdict` with the reason `state.json` could not be read.
fn noted(verdict: Verdict, fault: Option<&StateError>) -> Verdict {
    let Some(fault) = fault else {
        return verdict;
    };

    match verdict {
        Verdict::Allow => Verdict::Advice(fault.to_string()),
        Verdict::Advice(advice) => Verdict::Advice(format!("{advice}\n{fault}")),
        Verdict::Block(reason) => Verdict::Block(format!("{reason}\n{fault}")),
        deferred @ Verdict::Deferred(_) => deferred,
    }
}

/// In code mode a timeout backgrounds the command rather than ending it.
fn check_call_ms(vars: &dyn Vars) -> Option<u64> {
    vars.get("BASH_DEFAULT_TIMEOUT_MS")
        .filter(|_| {
            vars.get("CLAUDE_CODE_EXPERIMENTAL_CODE_MODE")
                .is_none_or(|mode| mode != "1")
        })
        .and_then(|ms| ms.parse().ok())
}

/// The guard's rules, after the refusal to ship while a question is unanswered.
fn answered_check(input: &hook::Input, ctx: &Ctx, meta: &Path, vocabulary: Vocabulary) -> Verdict {
    let tool = input.tool_name.as_deref().unwrap_or_default();

    let transcript = input
        .extra
        .get("transcript_path")
        .and_then(serde_json::Value::as_str);

    crate::unanswered::refusal(
        (tool, input.tool_input.as_ref()),
        meta,
        &ctx.ws,
        transcript,
        vocabulary,
    )
    .map_or_else(
        || check(input, ctx, vocabulary),
        |reason| Verdict::Block(reason.to_owned()),
    )
}

/// Why an `AskUserQuestion` that asks to ship is refused here, if it is.
fn ship_ask(
    input: &hook::Input,
    (root, meta): (&Path, &Path),
    ws: &str,
    review: bool,
    vocabulary: Vocabulary,
) -> Option<&'static str> {
    (input.tool_name.as_deref() == Some("AskUserQuestion")
        && !review
        && crate::ship_ask::applies(root, meta, ws))
    .then(|| {
        if crate::ship_ask::needs_review(root, meta, ws, vocabulary) {
            crate::ship_ask::SHIP_ASK_REASON
        } else {
            crate::ship_ask::SHIP_DIRECT_REASON
        }
    })
}

fn local_access(
    vars: &dyn Vars,
    home: &Path,
    dirs: Vec<String>,
    // the workspace's record grants access; false for a review
    local_dir: bool,
) -> LocalAccess {
    LocalAccess {
        granted: !dirs.is_empty() && local_dir,
        dirs,
        claude_config: claude_config(vars, home),
    }
}

fn tab_verdict(
    input: &hook::Input,
    vars: &dyn Vars,
    ctx: &OrchCtx,
    listed: &[String],
    vocabulary: Vocabulary,
) -> Verdict {
    let config_dir = claude_config(vars, &ctx.home);

    crate::local_dirs::tab_refusal(input, (&ctx.home, &ctx.root), listed, &config_dir).map_or_else(
        || orchestrator::check(input, ctx, vocabulary),
        Verdict::Block,
    )
}

fn claude_config(vars: &dyn Vars, home: &Path) -> PathBuf {
    vars.get("CLAUDE_CONFIG_DIR")
        .filter(|dir| !dir.is_empty())
        .map_or_else(|| home.join(".claude"), PathBuf::from)
}

#[must_use]
pub fn decide(input: &hook::Input, vars: &dyn Vars, providers: Registry, now_ms: u64) -> Decision {
    let none = |verdict| Decision {
        ws: None,
        verdict,
        allow_rm: None,
    };
    let Some(home) = vars.get("HOME").map(PathBuf::from) else {
        return none(Verdict::Block(
            "internal error, blocking to be safe: HOME is not set".to_owned(),
        ));
    };
    let root = root_of(vars, &home);
    let meta = root.join(".overbridge");
    let config_file = root.join("config.yml");
    let tab = vars.get("OVERBRIDGE_TAB").filter(|text| !text.is_empty());
    let named = vars.get("OVERBRIDGE_NAME").filter(|name| !name.is_empty());

    if let (Some(tab), None) = (&tab, &named) {
        return tab_decision(input, vars, providers, (root, home), tab);
    }

    let cwd = input
        .agent_cwd
        .clone()
        .or_else(|| input.cwd.clone())
        .map(PathBuf::from)
        .or_else(|| std::env::current_dir().ok());
    let Some(ws) = named.or_else(|| cwd.as_deref().and_then(|ch| workspace_of(&root, ch))) else {
        return none(Verdict::Allow);
    };
    let verdict = match config::load(&config_file, providers) {
        Ok(cfg) => {
            let record = facts(&meta, &ws);
            let review = record.review;
            let ship_ask = ship_ask(input, (&root, &meta), &ws, review, providers.vocabulary());
            let ctx = Ctx {
                local: local_access(vars, &home, cfg.local_dirs, !review && record.local_dir),
                root,
                ws: ws.clone(),
                home,
                read_paths: cfg.read_paths,
                read_root_config: cfg.read_root_config,
                setting: Setting::from(review),
                deny: cfg.deny,
                bot_reviewers: providers.bot_reviewers().collect(),
                require_check: cfg.require_check,
                require_check_scripts: cfg.require_check_scripts,
                check_wake: cfg.check_wake,
                check_call_ms: check_call_ms(vars),
                repos: record.repos,
                native: cfg.native,
                native_allow: cfg.native_allow,
                native_loaded: mcp_loaded(&meta, &ws),
                gh_direct: ob_proc::next_major().into(),
                gh_nudge: if cfg.gh_nudge {
                    GhNudge::Record(crate::gh_nudge::Nudge {
                        dir: meta.join("gh-nudge"),
                        window_ms: cfg.gh_window_ms,
                        now_ms,
                    })
                } else {
                    GhNudge::Off
                },
                next_major: ob_proc::next_major(),
                ship_ask,
                browser_mcp: cfg.browser_mcp,
            };

            noted(
                answered_check(input, &ctx, &meta, providers.vocabulary()),
                record.fault.as_ref(),
            )
        }
        Err(err) => Verdict::Block(format!("internal error, blocking to be safe: {err}")),
    };

    Decision {
        ws: Some(ws),
        verdict,
        allow_rm: None,
    }
}

fn tab_decision(
    input: &hook::Input,
    vars: &dyn Vars,
    providers: Registry,
    (root, home): (PathBuf, PathBuf),
    tab: &str,
) -> Decision {
    let meta = root.join(".overbridge");
    let cfg = config::load(&root.join("config.yml"), providers);
    let (native, native_allow) = orchestrator_native(&cfg);
    let ctx = OrchCtx {
        gh_direct: ob_proc::next_major().into(),
        root: root.clone(),
        plans_dir: meta.join("orchestration").join("plans"),
        home,
        native,
        native_allow,
        native_loaded: mcp_loaded(&meta, tab),
    };
    let listed = cfg
        .as_ref()
        .map_or(&[][..], |cfg| cfg.local_dirs.as_slice());
    let fault = damage(&meta);
    let verdict = noted(
        tab_verdict(input, vars, &ctx, listed, providers.vocabulary()),
        fault.as_ref(),
    );
    let allow_rm = matches!(verdict, Verdict::Allow | Verdict::Advice(_))
        .then(|| safe_rm_target(input, &root, &meta))
        .flatten();

    Decision {
        ws: Some(tab.to_owned()),
        verdict,
        allow_rm,
    }
}

#[cfg(test)]
mod tests {
    use super::{Verdict, damage, noted};
    use ob_proto::state_view::{self, Workspaces};
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    const WHY: &str = "state.json: expected a mapping, got an array";

    #[rstest]
    #[case::allow(Verdict::Allow, Verdict::Advice(WHY.to_owned()))]
    #[case::advice(Verdict::Advice("tip".to_owned()), Verdict::Advice(format!("tip\n{WHY}")))]
    #[case::block(Verdict::Block("no".to_owned()), Verdict::Block(format!("no\n{WHY}")))]
    fn a_damaged_state_is_named_beside_the_verdict(
        #[case] verdict: Verdict,
        #[case] want: Verdict,
    ) {
        let fault = state_view::parse("[]")
            .ok()
            .and_then(|state| Workspaces::of(&state).err());

        assert_eq!(noted(verdict, fault.as_ref()), want);
    }

    #[test]
    fn a_wrong_shape_is_damage_too() {
        let dir = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
        std::fs::write(dir.path().join("state.json"), r#"{"workspaces":[]}"#)
            .unwrap_or_else(|err| panic!("{err}"));

        assert_eq!(
            damage(dir.path()).map(|why| why.to_string()),
            Some("state.json: workspaces is an array, not a mapping".to_owned())
        );

        std::fs::write(
            dir.path().join("state.json"),
            r#"{"workspaces":{"ws1":[]}}"#,
        )
        .unwrap_or_else(|err| panic!("{err}"));

        assert_eq!(
            damage(dir.path()).map(|why| why.to_string()),
            Some("state.json: workspaces.ws1 is an array, not a mapping".to_owned())
        );
    }
}
