use ob_action::Action;
use ob_gui_api::control_ids::{
    AGENT_PICK_EFFORT_HIGH, AGENT_PICK_EFFORT_LOW, AGENT_PICK_EFFORT_MAX, AGENT_PICK_EFFORT_MEDIUM,
    ControlId,
};
use ob_gui_views::ActionCall;
use ob_proto::gui::{AgentSettings, SettingSource};
use serde_json::Value;

const MODELS: [(&str, &str); 3] = [("opus", "Opus"), ("sonnet", "Sonnet"), ("haiku", "Haiku")];
const EFFORTS: [(&str, &str); 4] = [
    ("low", "Low"),
    ("medium", "Medium"),
    ("high", "High"),
    ("max", "Max"),
];
pub(crate) const EFFORT_CONTROLS: [ControlId; EFFORTS.len()] = [
    AGENT_PICK_EFFORT_LOW,
    AGENT_PICK_EFFORT_MEDIUM,
    AGENT_PICK_EFFORT_HIGH,
    AGENT_PICK_EFFORT_MAX,
];
const CLEAR: &str = "default";
const UNSET: &str = "Default";

pub(crate) const KEPT: &str = "Changes start with the next turn. The conversation is kept.";
pub(crate) const PENDING: &str = "The change waits for the current turn to end.";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Field {
    Model,
    Effort,
}

impl Field {
    const fn arg(self) -> &'static str {
        match self {
            Self::Model => "model",
            Self::Effort => "effort",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Choice {
    pub(crate) value: &'static str,
    pub(crate) label: &'static str,
    pub(crate) chosen: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Picker {
    pub(crate) model: String,
    pub(crate) effort: Option<String>,
    pub(crate) own: bool,
    pub(crate) pending: bool,
    pub(crate) models: Vec<Choice>,
    pub(crate) efforts: Vec<Choice>,
    pub(crate) from: String,
    pub(crate) back: Option<String>,
}

fn model_name(value: &str) -> String {
    MODELS
        .iter()
        .find(|(id, _)| *id == value)
        .map_or_else(|| value.to_owned(), |(_, label)| (*label).to_owned())
}

fn effort_name(value: &str) -> String {
    EFFORTS
        .iter()
        .find(|(id, _)| *id == value)
        .map_or_else(|| value.to_owned(), |(_, label)| (*label).to_owned())
}

fn both(model: String, effort: Option<String>) -> String {
    match effort {
        Some(effort) => format!("{model}, {effort}"),
        None => model,
    }
}

/// The model and effort under the workspace's or orchestrator's own choice.
fn base_words(settings: &AgentSettings) -> String {
    let below = |setting: &ob_proto::gui::Setting| {
        if setting.source == SettingSource::Workspace {
            setting.base.clone()
        } else {
            setting.value.clone()
        }
    };

    both(
        below(&settings.model).map_or_else(|| UNSET.to_owned(), |value| model_name(&value)),
        below(&settings.effort).map(|value| effort_name(&value)),
    )
}

/// [`picker`] in the orchestrator's words.
pub(crate) fn orchestrator(settings: &AgentSettings) -> Picker {
    let shown = picker(settings, None);
    let configured = [settings.model.source, settings.effort.source].contains(&SettingSource::Role);
    let from = if shown.own {
        format!(
            "Chosen here. The configured orchestrator uses {}.",
            base_words(settings)
        )
    } else if configured {
        "The configured orchestrator uses this.".to_owned()
    } else {
        "Claude picks its own default.".to_owned()
    };

    Picker { from, ..shown }
}

/// The model and effort `call` changes, worded for `set-model`; none keeps the session's.
pub(crate) fn changes(
    settings: &AgentSettings,
    call: &ActionCall,
) -> (Option<String>, Option<String>) {
    let (model, effort) = chosen(settings, call);
    let named = |field: Field, value: Option<String>| {
        call.args
            .get(field.arg())
            .map(|_| value.unwrap_or_else(|| CLEAR.to_owned()))
    };

    (named(Field::Model, model), named(Field::Effort, effort))
}

/// The model and effort in use after `call`; none is Claude's default.
fn chosen(settings: &AgentSettings, call: &ActionCall) -> (Option<String>, Option<String>) {
    let next = |setting: &ob_proto::gui::Setting, field: Field| match call
        .args
        .get(field.arg())
        .and_then(Value::as_str)
    {
        Some(CLEAR) if setting.source == SettingSource::Workspace => setting.base.clone(),
        Some(CLEAR) | None => setting.value.clone(),
        Some(value) => Some(value.to_owned()),
    };

    (
        next(&settings.model, Field::Model),
        next(&settings.effort, Field::Effort),
    )
}

/// What the orchestrator would run on after `call`, in words.
pub(crate) fn after(settings: &AgentSettings, call: &ActionCall) -> String {
    let (model, effort) = chosen(settings, call);

    both(
        model.map_or_else(|| UNSET.to_owned(), |value| model_name(&value)),
        effort.map(|value| effort_name(&value)),
    )
}

pub(crate) fn picker(settings: &AgentSettings, repo: Option<&str>) -> Picker {
    let (model, effort) = (&settings.model, &settings.effort);
    let own = [model, effort]
        .iter()
        .any(|setting| setting.source == SettingSource::Workspace);
    let base = base_words(settings);
    let used = |source: SettingSource, what: &str| match source {
        SettingSource::Config => format!("Every Claude agent uses {what}."),
        SettingSource::Role => {
            let repo = repo.unwrap_or("this repo");
            format!("Implementers in {repo} use {what}.")
        }
        SettingSource::Workspace | SettingSource::Default | SettingSource::Unknown => {
            "Claude picks its own default.".to_owned()
        }
    };
    let from = if own {
        format!("Only for this workspace. Implementers here normally use {base}.")
    } else {
        match (model.source, effort.source) {
            (SettingSource::Default, source) | (source, SettingSource::Default) => {
                used(source, "this")
            }
            (first, second) if first == second => used(first, "this"),
            (first, second) => format!(
                "{} {}",
                used(first, "this model"),
                used(second, "this effort")
            ),
        }
    };

    let from = match &settings.reason {
        Some(reason) => format!("{from} Planning effort: {reason}."),
        None => from,
    };

    Picker {
        model: model
            .value
            .as_deref()
            .map_or_else(|| UNSET.to_owned(), model_name),
        effort: effort.value.as_deref().map(effort_name),
        own,
        pending: settings.pending,
        models: MODELS
            .iter()
            .map(|&(value, label)| Choice {
                value,
                label,
                chosen: model.value.as_deref() == Some(value),
            })
            .collect(),
        efforts: EFFORTS
            .iter()
            .map(|&(value, label)| Choice {
                value,
                label,
                chosen: effort.value.as_deref() == Some(value),
            })
            .collect(),
        from,
        back: own.then(|| format!("Go back to {base}")),
    }
}

impl Picker {
    pub(crate) fn words(&self) -> String {
        both(self.model.clone(), self.effort.clone())
    }
}

fn call(ws: &str, args: &[(&str, &str)]) -> ActionCall {
    ActionCall {
        action: Action::Model,
        args: std::iter::once(("workspace", ws))
            .chain(args.iter().copied())
            .map(|(key, value)| (key.to_owned(), Value::from(value)))
            .collect(),
    }
}

pub(crate) fn choose(
    ws: &str,
    settings: &AgentSettings,
    field: Field,
    value: &str,
) -> Option<ActionCall> {
    let setting = match field {
        Field::Model => &settings.model,
        Field::Effort => &settings.effort,
    };
    if setting.value.as_deref() == Some(value) {
        return None;
    }
    let value = if setting.base.as_deref() == Some(value) {
        CLEAR
    } else {
        value
    };

    Some(call(ws, &[(field.arg(), value)]))
}

pub(crate) fn go_back(ws: &str) -> ActionCall {
    call(
        ws,
        &[(Field::Model.arg(), CLEAR), (Field::Effort.arg(), CLEAR)],
    )
}

#[cfg(test)]
mod tests {
    use ob_proto::gui::Setting;
    use pretty_assertions::assert_eq;
    use serde_json::json;

    use super::*;

    fn setting(value: Option<&str>, source: SettingSource, base: Option<&str>) -> Setting {
        Setting {
            value: value.map(str::to_owned),
            source,
            base: base.map(str::to_owned),
        }
    }

    fn settings(model: Setting, effort: Setting) -> AgentSettings {
        AgentSettings {
            model,
            effort,
            pending: false,
            error: None,
            reason: None,
        }
    }

    #[test]
    fn a_running_session_hears_only_what_a_pick_changes() {
        use SettingSource::{Role, Workspace};
        let picked = settings(
            setting(Some("haiku"), Workspace, None),
            setting(Some("high"), Role, None),
        );

        assert_eq!(
            [
                changes(&picked, &call("w", &[("effort", "max")])),
                changes(&picked, &call("w", &[("model", CLEAR)])),
            ],
            [
                (None, Some("max".to_owned())),
                (Some("default".to_owned()), None)
            ]
        );
    }

    #[test]
    fn the_orchestrator_picker_names_its_own_source_and_what_a_change_gives() {
        use SettingSource::{Role, Workspace};
        let chosen = settings(
            setting(Some("haiku"), Workspace, Some("opus")),
            setting(Some("high"), Role, None),
        );

        let shown = orchestrator(&chosen);

        assert_eq!(
            (shown.from.as_str(), shown.back.as_deref()),
            (
                "Chosen here. The configured orchestrator uses Opus, High.",
                Some("Go back to Opus, High")
            )
        );
        assert_eq!(
            [
                after(&chosen, &go_back("@root")),
                after(&chosen, &call("@root", &[("effort", "max")])),
            ],
            ["Opus, High", "Haiku, Max"]
        );
    }

    #[test]
    fn the_picker_says_what_runs_and_where_it_comes_from() {
        use SettingSource::{Config, Default as Unset, Role, Workspace};
        let cases = [
            (
                settings(
                    setting(Some("opus"), Workspace, Some("sonnet")),
                    setting(Some("high"), Role, None),
                ),
                "Opus, High",
                "Only for this workspace. Implementers here normally use Sonnet, High.",
                Some("Go back to Sonnet, High"),
            ),
            (
                settings(
                    setting(Some("claude-x"), Workspace, None),
                    setting(None, Unset, None),
                ),
                "claude-x",
                "Only for this workspace. Implementers here normally use Default.",
                Some("Go back to Default"),
            ),
            (
                settings(
                    setting(Some("opus"), Role, None),
                    setting(Some("max"), Role, None),
                ),
                "Opus, Max",
                "Implementers in app use this.",
                None,
            ),
            (
                settings(
                    setting(None, Unset, None),
                    setting(Some("low"), Config, None),
                ),
                "Default, Low",
                "Every Claude agent uses this.",
                None,
            ),
            (
                settings(
                    setting(Some("opus"), Config, None),
                    setting(Some("high"), Role, None),
                ),
                "Opus, High",
                "Every Claude agent uses this model. Implementers in app use this effort.",
                None,
            ),
            (
                settings(setting(None, Unset, None), setting(None, Unset, None)),
                "Default",
                "Claude picks its own default.",
                None,
            ),
        ];

        for (settings, words, from, back) in cases {
            let shown = picker(&settings, Some("app"));

            assert_eq!(
                (
                    shown.words().as_str(),
                    shown.from.as_str(),
                    shown.back.as_deref()
                ),
                (words, from, back)
            );
        }
    }

    #[test]
    fn a_choice_sets_the_workspace_and_the_configured_value_clears_it() {
        let shown = settings(
            setting(Some("opus"), SettingSource::Workspace, Some("sonnet")),
            setting(Some("high"), SettingSource::Role, None),
        );
        let cases = [
            (
                Field::Model,
                "haiku",
                Some(json!({"workspace": "w1", "model": "haiku"})),
            ),
            (
                Field::Model,
                "sonnet",
                Some(json!({"workspace": "w1", "model": "default"})),
            ),
            (Field::Model, "opus", None),
            (
                Field::Effort,
                "max",
                Some(json!({"workspace": "w1", "effort": "max"})),
            ),
            (Field::Effort, "high", None),
        ];

        for (field, value, want) in cases {
            let got = choose("w1", &shown, field, value).map(|call| Value::Object(call.args));

            assert_eq!(got, want, "{field:?} {value}");
        }
        assert_eq!(
            Value::Object(go_back("w1").args),
            json!({"workspace": "w1", "model": "default", "effort": "default"})
        );
    }
}
