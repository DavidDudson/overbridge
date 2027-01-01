//! What starts an orchestration tab's Claude.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};

use crate::chosen::{Chosen, chosen_orchestrator};
use crate::invocation::hyperlink_default;
use ob_config::load_root_layers;
use ob_proc::tree::ORCHESTRATION_ENV;
use ob_proto::state::AgentLaunch;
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OrchestrationLaunch {
    /// Follows the caller's arguments.
    pub first: Vec<String>,
    pub argv: Vec<String>,
    /// Written by this launch.
    pub settings: PathBuf,
    /// Added to this process's env.
    pub env: Vars,
}

/// Without a prompt (a non-flag word, or anything after `--`), the orchestrator triages every open PR as it opens.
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

/// What the user picked for the orchestrator, which no other tab takes. Why a choice was not read goes to `err`.
fn chosen_for(meta: &Path, tab: &str, err: &mut dyn Write) -> AgentLaunch {
    let chosen = if tab == ROOT_TAB {
        chosen_orchestrator(meta)
    } else {
        Chosen::default()
    };
    if let Some(why) = &chosen.error {
        drop(writeln!(err, "overbridge: {why}"));
    }

    chosen.own()
}

/// Writes the settings file.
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
    let layers = load_root_layers(&root.join("config.yml"), site.env.vocabulary)
        .map_err(|fault| Failure::say(fault.to_string()))?;
    let (name, value) = code_mode_default(inherited.get(CODE_MODE_ENV).map(String::as_str));
    let mut env = Vars::from([(name, value), hyperlink_default(inherited)]);

    if let Some(mode) = layers
        .to_json()
        .pointer(&format!("/agentLaunch/claude/env/{CODE_MODE_ENV}"))
        .and_then(Value::as_str)
    {
        env.insert(CODE_MODE_ENV.to_owned(), mode.to_owned());
    }
    if let Some(value) = layers
        .to_json()
        .pointer("/agentLaunch/claude/env/FORCE_HYPERLINK")
        .and_then(Value::as_str)
    {
        env.insert("FORCE_HYPERLINK".to_owned(), value.to_owned());
    }
    env.insert("OVERBRIDGE_NAME".to_owned(), String::new());
    env.insert(ORCHESTRATION_ENV.to_owned(), tab.to_owned());
    env.insert("OVERBRIDGE_ROOT".to_owned(), root.display().to_string());
    let files = SiteFiles::of(site.var);
    let at = files.site(&root, &root, site.env.vocabulary);
    let warned = RefCell::new(Vec::new());
    let warn = |text: &str| warned.borrow_mut().push(text.to_owned());
    let settings =
        scaffold_orchestration(&at, tab, &warn).map_err(|fault| Failure::say(fault.to_string()))?;
    let prompt = orchestrator_system_prompt(&at, &warn);

    for line in warned.take() {
        drop(writeln!(site.err, "{line}"));
    }
    let chosen = chosen_for(&site.env.meta(), tab, &mut *site.err);
    let role = role_of(layers.to_json(), "orchestrator")
        .map_or_else(|| chosen.clone(), |role| layer_role(&role, &chosen));
    let flags = layer_role(&role, &ob_ws::launch_of(BTreeMap::new(), first.clone())).args;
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

/// [`launch_of`] for `tab`'s first session, with nothing after the caller's arguments.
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

    #[test]
    fn only_the_orchestrator_takes_the_users_choice() {
        let dir = tempfile::tempdir().unwrap();
        let args = vec!["--model".to_owned(), "haiku".to_owned()];
        let launch = ob_ws::launch_of(BTreeMap::new(), args.clone());
        crate::change_orchestrator(dir.path(), |held| Some(held.replaced_by(Some(launch))))
            .unwrap();

        assert_eq!(
            (
                chosen_for(dir.path(), "@root", &mut Vec::new()).args,
                chosen_for(dir.path(), "@explore", &mut Vec::new()).args
            ),
            (args, Vec::new())
        );
    }

    #[test]
    fn a_damaged_choice_is_reported() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("state.json"), "[]").unwrap();
        let mut err = Vec::new();

        let args = chosen_for(dir.path(), "@root", &mut err).args;

        assert_eq!(
            (args, String::from_utf8(err).unwrap()),
            (
                Vec::new(),
                "overbridge: state.json: expected a mapping, got an array\n".to_owned()
            )
        );
    }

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

        assert_eq!(found.map_or_default(|launch| launch.args), words(want));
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
