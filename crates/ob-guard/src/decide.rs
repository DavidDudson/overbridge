//! The guard's decision for a call, as `guardReason` in `src/guard.ts` makes it.
//!
//! It is the orchestrator's rules for an orchestration tab, else the
//! workspace rules, with the root config read through [`config::load`] and the per-item `gh` read nudge keeping its record.

use std::path::{Path, PathBuf};

use ob_proto::hook;

use crate::config::{self, Sources};
use crate::orchestrator::{self, OrchCtx};
use crate::rm_allow;
use crate::scope::{Vars, is_review, mcp_loaded, repos_of, root_of, workspace_of};
use crate::tools::{Agent, Ctx, GhNudge, NativeMode, Setting, Verdict, check};

/// What the guard decided.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Decision {
    /// The workspace (or tab) the call belongs to; `None` outside every workspace.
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

/// The workspace the orchestrator's call removes, when `rm_allow` says that is safe to do without a prompt.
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

/// `guardReason` plus `safeRmAllow`. `version` keys the TypeScript config cache (empty: never use it). `agent` is whose call it is.
#[must_use]
pub fn decide(
    input: &hook::Input,
    vars: &dyn Vars,
    version: &str,
    now_ms: u64,
    agent: Agent,
) -> Decision {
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
    let cache = meta.join("guard-config.json");
    let config_file = root.join("config.yml");
    let sources = Sources {
        cache: &cache,
        config: &config_file,
        version,
        no_cache: vars
            .get("OVERBRIDGE_NO_GUARD_CACHE")
            .is_some_and(|value| !value.is_empty()),
    };
    let tab = vars.get("OVERBRIDGE_TAB").filter(|text| !text.is_empty());
    let named = vars.get("OVERBRIDGE_NAME").filter(|name| !name.is_empty());

    if let (Some(tab), None) = (&tab, &named) {
        let cfg = config::load(&sources);
        let (native, native_allow) = orchestrator_native(&cfg);
        let ctx = OrchCtx {
            root: root.clone(),
            plans_dir: meta.join("orchestration").join("plans"),
            home,
            native,
            native_allow,
            native_loaded: mcp_loaded(&meta, tab),
        };
        let verdict = orchestrator::check(input, &ctx);
        let allow_rm = matches!(verdict, Verdict::Allow | Verdict::Advice(_))
            .then(|| safe_rm_target(input, &root, &meta))
            .flatten();

        return Decision {
            ws: Some(tab.clone()),
            verdict,
            allow_rm,
        };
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
    let verdict = match config::load(&sources) {
        Ok(cfg) => {
            let review = is_review(&meta, &ws);
            let ship_ask = input.tool_name.as_deref() == Some("AskUserQuestion")
                && cfg.local_review
                && !review
                && crate::ship_ask::applies(&root, &meta, &ws);
            let ctx = Ctx {
                root,
                ws: ws.clone(),
                home,
                read_paths: cfg.read_paths,
                read_root_config: cfg.read_root_config,
                setting: Setting::from(review),
                deny: cfg.deny,
                require_check: cfg.require_check,
                require_check_scripts: cfg.require_check_scripts,
                check_wake: cfg.check_wake,
                repos: repos_of(&meta, &ws),
                native: cfg.native,
                native_allow: cfg.native_allow,
                native_loaded: mcp_loaded(&meta, &ws),
                gh_nudge: if cfg.gh_nudge {
                    GhNudge::Record(crate::gh_nudge::Nudge {
                        dir: meta.join("gh-nudge"),
                        window_ms: cfg.gh_window_ms,
                        now_ms,
                    })
                } else {
                    GhNudge::Off
                },
                ship_ask,
                browser_mcp: cfg.browser_mcp,
                agent,
            };

            check(input, &ctx)
        }
        Err(err) => Verdict::Block(format!("internal error, blocking to be safe: {err}")),
    };

    Decision {
        ws: Some(ws),
        verdict,
        allow_rm: None,
    }
}
