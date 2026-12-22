//! What starts an orchestration tab's Claude: its argv, settings and env (`firstSessionArgs` and `orchestrationArgs` of `src/claude.ts`).

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::PathBuf;

use ob_cli::load_root_layers;
use ob_proc::tree::ORCHESTRATION_ENV;
use ob_ws::ORCHESTRATOR_LAUNCH_PROMPT;
use ob_ws::{
    CODE_MODE_ENV, code_mode_default, layer_role, orchestrator_system_prompt,
    scaffold_orchestration,
};
use serde_json::Value;

use crate::failure::Failure;
use crate::invocation::{Vars, mcp_json, role_of};
use crate::site::{Site, SiteFiles};

const ROOT_TAB: &str = "@root";

/// What an orchestration tab's Claude is started with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OrchestrationLaunch {
    /// The first session's arguments after the caller's.
    pub first: Vec<String>,
    /// The whole argv.
    pub argv: Vec<String>,
    /// The settings file it loads, which this wrote.
    pub settings: PathBuf,
    /// What the loop adds to this process's env.
    pub env: Vars,
}

/// The first session's args: unless they carry a prompt (a word that is not a flag, or anything after `--`), the orchestrator triages
/// every open PR as it opens.
#[must_use]
pub fn first_session_args(tab: &str, extra: &[String]) -> Vec<String> {
    let has_prompt = extra
        .iter()
        .any(|word| word == "--" || !word.starts_with('-'));
    let mut args = extra.to_vec();

    if tab == ROOT_TAB && !has_prompt {
        args.push("--".to_owned());
        args.push(ORCHESTRATOR_LAUNCH_PROMPT.to_owned());
    }

    args
}

/// The orchestrator's `claude` argv: its settings (hooks and guard) and its brief appended to the system prompt.
fn orchestration_args(settings: &str, mcp: &str, prompt: &str, extra: &[String]) -> Vec<String> {
    [
        "claude",
        "--settings",
        settings,
        "--mcp-config",
        mcp,
        "--append-system-prompt",
        prompt,
    ]
    .iter()
    .map(|word| (*word).to_owned())
    .chain(extra.iter().cloned())
    .collect()
}

#[must_use]
pub fn process_env() -> Vars {
    std::env::vars_os()
        .filter_map(|(name, value)| Some((name.into_string().ok()?, value.into_string().ok()?)))
        .collect()
}

/// What an orchestration tab's session starts with: the settings written, the env the loop adds and the argv over `extra`.
///
/// # Errors
///
/// A [`Failure`] saying why it could not be done.
pub fn launch_of(
    site: &mut Site<'_>,
    tab: &str,
    first: Vec<String>,
    inherited: &Vars,
) -> Result<OrchestrationLaunch, Failure> {
    let root = site.env.root.clone();
    let layers = load_root_layers(&root.join("config.yml"))
        .map_err(|fault| Failure::say(fault.to_string()))?;
    let (name, value) = code_mode_default(inherited.get(CODE_MODE_ENV).map(String::as_str));
    let mut env = Vars::from([(name, value)]);

    if let Some(mode) = layers
        .to_json()
        .pointer(&format!("/agentLaunch/claude/env/{CODE_MODE_ENV}"))
        .and_then(Value::as_str)
    {
        env.insert(CODE_MODE_ENV.to_owned(), mode.to_owned());
    }
    env.insert("OVERBRIDGE_NAME".to_owned(), String::new());
    env.insert(ORCHESTRATION_ENV.to_owned(), tab.to_owned());
    env.insert("OVERBRIDGE_ROOT".to_owned(), root.display().to_string());
    let files = SiteFiles::of(site.var);
    let at = files.site(&root, &root);
    let warned = RefCell::new(Vec::new());
    let warn = |text: &str| warned.borrow_mut().push(text.to_owned());
    let settings =
        scaffold_orchestration(&at, tab, &warn).map_err(|fault| Failure::say(fault.to_string()))?;
    let prompt = orchestrator_system_prompt(&at, &warn);

    for line in warned.take() {
        drop(writeln!(site.err, "{line}"));
    }
    let flags = role_of(&layers.to_json(), "orchestrator").map_or_else(
        || first.clone(),
        |role| layer_role(&role, &ob_ws::launch_of(BTreeMap::new(), first.clone())).args,
    );
    let argv = orchestration_args(
        &settings.display().to_string(),
        &mcp_json(site),
        &prompt,
        &flags,
    );

    Ok(OrchestrationLaunch {
        first,
        argv,
        settings,
        env,
    })
}

/// [`launch_of`] for `tab`'s first session with nothing after the caller's arguments.
///
/// # Errors
/// The root config cannot be read or a settings file cannot be written.
pub fn first_launch_of(
    site: &mut Site<'_>,
    tab: &str,
    inherited: &Vars,
) -> Result<OrchestrationLaunch, Failure> {
    launch_of(site, tab, first_session_args(tab, &[]), inherited)
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    fn words(items: &[&str]) -> Vec<String> {
        items.iter().map(|word| (*word).to_owned()).collect()
    }

    #[rstest]
    #[case::both(r#"{"agentRoles":{"orchestrator":{"model":"m","effort":"low"}}}"#, &["--model", "m", "--effort", "low"])]
    #[case::effort_only(r#"{"agentRoles":{"orchestrator":{"effort":"max"}}}"#, &["--effort", "max"])]
    #[case::empty_role(r#"{"agentRoles":{"orchestrator":{}}}"#, &[])]
    #[case::other_role(r#"{"agentRoles":{"reviewer":{"model":"m"}}}"#, &[])]
    #[case::unset("{}", &[])]
    fn a_role_is_read_from_the_root_config(#[case] root: &str, #[case] want: &[&str]) {
        let found = role_of(
            &serde_json::from_str(root).unwrap_or_default(),
            "orchestrator",
        );

        assert_eq!(
            found.map(|launch| launch.args).unwrap_or_default(),
            words(want)
        );
    }

    #[rstest]
    #[case::plain("@root", &[], &["--", ORCHESTRATOR_LAUNCH_PROMPT])]
    #[case::flags("@root", &["--continue"], &["--continue", "--", ORCHESTRATOR_LAUNCH_PROMPT])]
    #[case::a_flag_value_counts_as_a_prompt("@root", &["--model", "opus"], &["--model", "opus"])]
    #[case::a_word_is_a_prompt("@root", &["fix it"], &["fix it"])]
    #[case::dashes_start_a_prompt("@root", &["--", "say hi"], &["--", "say hi"])]
    #[case::other_tabs_get_no_triage("@other", &[], &[])]
    fn the_first_session_triages_unless_a_prompt_is_given(
        #[case] tab: &str,
        #[case] extra: &[&str],
        #[case] want: &[&str],
    ) {
        assert_eq!(first_session_args(tab, &words(extra)), words(want));
    }

    #[test]
    fn the_orchestrators_argv_carries_its_settings_and_brief() {
        assert_eq!(
            orchestration_args("/s.json", "{}", "brief", &words(&["--", "go"])),
            words(&[
                "claude",
                "--settings",
                "/s.json",
                "--mcp-config",
                "{}",
                "--append-system-prompt",
                "brief",
                "--",
                "go"
            ]),
        );
    }
}
