//! Observe-mode sandbox: judge what a tool call reaches against the root `sandbox:` policy and keep the would-prompt events.
//!
//! Never changes a call. A missing, unreadable or invalid config, or a policy that is off, records nothing.

use std::fs;
use std::path::Path;

use ob_sandbox::config::Mode;
use ob_sandbox::{Call, Ctx, SandboxSection, events};
use ob_section::Section as _;
use serde_json::Value;

use crate::env::Env;
use crate::history::{MAX_FILE_BYTES, append_trim, store_file};

pub(crate) fn section(root: &Path) -> Option<SandboxSection> {
    let text = fs::read_to_string(root.join("config.yml")).ok()?;

    let parsed = text.contains("sandbox") || text.contains("webhooks");
    let json = if parsed {
        ob_config::parse_yaml(&text, "config.yml").ok()?
    } else {
        Value::Null
    };
    let mut section = SandboxSection::load(&json)
        .ok()
        .filter(|section| section.mode != Mode::Off)?;

    if let Some(port) = json.pointer("/webhooks/port").and_then(Value::as_u64) {
        section.web_ports.push(port.to_string());
    }

    Some(section)
}

/// Append the events `input` earns for workspace `ws`.
pub(crate) fn record(cfg: &SandboxSection, env: &Env, input: &Value, now: u64) {
    let Some(ws) = env.ws() else {
        return;
    };
    let meta = env.meta();
    let root = env.root.to_string_lossy();
    let home = env.home.to_string_lossy();
    let call = Call {
        ctx: Ctx {
            root: &root,
            ws,
            home: &home,
        },
        agent: "claude",
        now,
    };

    for event in events(cfg, &call, input) {
        drop(append_trim(
            &store_file(&meta, "sandbox", ws),
            &event,
            MAX_FILE_BYTES,
        ));
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use serde_json::json;

    use super::*;

    fn env(root: &Path) -> Env {
        Env::from_vars(
            &|key| {
                (key == "OVERBRIDGE_ROOT")
                    .then(|| root.to_string_lossy().into_owned())
                    .or_else(|| (key == "OVERBRIDGE_NAME").then(|| "ws1".to_owned()))
            },
            Path::new("/home/u"),
        )
    }

    #[test]
    fn a_config_without_the_section_observes_and_off_or_no_config_records_nothing() {
        let root = tempfile::tempdir().unwrap();

        assert!(section(root.path()).is_none());

        fs::write(root.path().join("config.yml"), "version: 1\n").unwrap();
        assert_eq!(
            section(root.path()).map(|cfg| cfg.mode),
            Some(Mode::Observe)
        );

        fs::write(
            root.path().join("config.yml"),
            "{\"sandbox\": {\"mode\": \"off\"}}\n",
        )
        .unwrap();
        assert!(section(root.path()).is_none());

        fs::write(root.path().join("config.yml"), "sandbox:\n  mode: off\n").unwrap();
        assert!(section(root.path()).is_none());
    }

    #[test]
    fn an_observed_call_appends_would_prompt_events_under_the_meta_folder() {
        let root = tempfile::tempdir().unwrap();

        fs::write(
            root.path().join("config.yml"),
            "sandbox:\n  mode: observe\n",
        )
        .unwrap();

        let cfg = section(root.path()).unwrap();
        let env = env(root.path());
        let meta = root.path().join(".overbridge");
        let input =
            json!({ "tool_name": "WebFetch", "tool_input": { "url": "https://example.com/x" } });

        record(&cfg, &env, &input, 5);

        let text = fs::read_to_string(meta.join("sandbox/ws1.jsonl")).unwrap();
        let event: Value = serde_json::from_str(text.trim()).unwrap();

        assert_eq!(
            (
                event["verdict"].as_str(),
                event["class"].as_str(),
                event["target"].as_str(),
                event["tool"].as_str()
            ),
            (
                Some("would-prompt"),
                Some("net"),
                Some("example.com"),
                Some("WebFetch")
            )
        );
    }
}
