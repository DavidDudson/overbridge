//! The welcome's risk profiles: what each writes, what `config.yml` keeps and the batch a choice saves.
//! A profile is ordinary setting values, never a key of its own.

use ob_proto::gui::{ConfigSetting, ConfigSettings, ConfigSource};
use serde_json::{Map, Value, json};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RiskProfile {
    Careful,
    /// Resets every key, so each takes its default.
    Standard,
    HandsOff,
}

impl RiskProfile {
    /// In the order shown.
    pub const ALL: [Self; 3] = [Self::Careful, Self::Standard, Self::HandsOff];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProfileChoice {
    Profile(RiskProfile),
    /// The values held match no profile; choosing this writes nothing.
    Keep,
}

impl ProfileChoice {
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Profile(RiskProfile::Careful) => "Careful",
            Self::Profile(RiskProfile::Standard) => "Standard",
            Self::Profile(RiskProfile::HandsOff) => "Hands-off",
            Self::Keep => "Keep my settings",
        }
    }
}

#[derive(Debug, Clone, Copy)]
enum Write {
    Bool(bool),
    Word(&'static str),
}

impl Write {
    fn value(self) -> Value {
        match self {
            Self::Bool(on) => json!(on),
            Self::Word(word) => json!(word),
        }
    }
}

struct Key {
    path: &'static str,
    /// Its name among the keys of one line.
    short: &'static str,
    careful: Write,
    hands_off: Write,
}

struct Line {
    label: &'static str,
    /// What Careful, Standard and Hands-off set, in words.
    says: [&'static str; 3],
    keys: &'static [Key],
}

const fn key(key: &'static str, short: &'static str, careful: Write, hands_off: Write) -> Key {
    Key {
        path: key,
        short,
        careful,
        hands_off,
    }
}

const ON_OFF: (Write, Write) = (Write::Bool(true), Write::Bool(false));

const COMMENT_MODE: &str = "defaults.comments.mode";

pub(crate) const LOCAL_REVIEW: &str = "defaults.agent.local-review";

const LINES: [Line; 7] = [
    Line {
        label: "Local review before shipping",
        says: ["On", "By your repo role", "Off"],
        keys: &[key(LOCAL_REVIEW, "", ON_OFF.0, ON_OFF.1)],
    },
    Line {
        label: "You approve comments / agent files / READMEs / docs",
        says: ["All four", "Comments only", "None"],
        keys: &[
            key(
                "defaults.agent.approvals.comments",
                "comments",
                ON_OFF.0,
                ON_OFF.1,
            ),
            key(
                "defaults.agent.approvals.agent-files",
                "agent files",
                ON_OFF.0,
                ON_OFF.1,
            ),
            key(
                "defaults.agent.approvals.readmes",
                "READMEs",
                ON_OFF.0,
                ON_OFF.1,
            ),
            key("defaults.agent.approvals.docs", "docs", ON_OFF.0, ON_OFF.1),
        ],
    },
    Line {
        label: "Plan approval",
        says: ["You approve", "You approve", "Automatic"],
        keys: &[key(
            "defaults.loop.approve",
            "",
            Write::Word("ask"),
            Write::Word("auto"),
        )],
    },
    Line {
        label: "New PRs open",
        says: ["Draft", "Draft", "Ready on green"],
        keys: &[key(
            "defaults.agent.pr-open",
            "",
            Write::Word("draft"),
            Write::Word("ready-on-green"),
        )],
    },
    Line {
        label: "Merge ready PRs in your own repos",
        says: ["No", "Yes", "Yes"],
        keys: &[key(
            "watch.automerge",
            "",
            Write::Bool(false),
            Write::Bool(true),
        )],
    },
    Line {
        label: "Auto-merge on all your PRs",
        says: ["Off", "Off", "Off"],
        keys: &[key(
            "defaults.agent.auto-merge",
            "",
            Write::Bool(false),
            Write::Bool(false),
        )],
    },
    Line {
        label: "Comments posted on your behalf",
        says: ["You approve drafts", "Posted", "Posted"],
        keys: &[key(
            COMMENT_MODE,
            "",
            Write::Word("proposal"),
            Write::Word("all"),
        )],
    },
];

/// The entry for `key` in either spelling, the one `config.yml` or the environment sets first.
pub(crate) fn entry<'a>(settings: &'a ConfigSettings, key: &str) -> Option<&'a ConfigSetting> {
    let plain = key.strip_prefix("defaults.").unwrap_or(key);
    let named = || {
        settings
            .settings
            .iter()
            .filter(|setting| setting.key == key || setting.key == plain)
    };

    // config.yml's older switch for every repo, which the agent key would otherwise override
    let older = (key == LOCAL_REVIEW)
        .then(|| {
            settings
                .settings
                .iter()
                .find(|setting| setting.key == "watch.local-review" && locked(setting))
        })
        .flatten();

    named()
        .find(|setting| locked(setting))
        .or(older)
        .or_else(|| named().next())
}

pub(crate) fn locked(setting: &ConfigSetting) -> bool {
    setting.line.is_some() || setting.source == ConfigSource::Env
}

/// Who keeps a locked value.
pub(crate) const fn locked_by(setting: &ConfigSetting) -> &'static str {
    if setting.line.is_some() {
        "config.yml"
    } else {
        "the environment"
    }
}

/// The keys a save may write.
fn open_keys(
    settings: &ConfigSettings,
) -> impl Iterator<Item = (&'static Key, Option<&ConfigSetting>)> {
    LINES
        .iter()
        .flat_map(|line| line.keys)
        .map(|key| (key, entry(settings, key.path)))
        .filter(|(_, held)| !held.is_some_and(locked))
}

fn written(profile: RiskProfile, key: &Key) -> Option<Value> {
    match profile {
        RiskProfile::Careful => Some(key.careful.value()),
        RiskProfile::Standard => None,
        RiskProfile::HandsOff => Some(key.hands_off.value()),
    }
}

/// Whether saving `profile` would change no value.
fn matches(settings: &ConfigSettings, profile: RiskProfile) -> bool {
    open_keys(settings).all(|(key, held)| {
        written(profile, key).map_or_else(
            || held.is_none_or(|held| held.source != ConfigSource::App),
            |wanted| {
                held.and_then(|held| serde_json::from_str::<Value>(&held.value).ok())
                    == Some(wanted)
            },
        )
    })
}

/// Standard when nothing was changed, else the profile the values are, else to keep them.
fn preselected(settings: &ConfigSettings) -> ProfileChoice {
    [
        RiskProfile::Standard,
        RiskProfile::Careful,
        RiskProfile::HandsOff,
    ]
    .into_iter()
    .find(|profile| matches(settings, *profile))
    .map_or(ProfileChoice::Keep, ProfileChoice::Profile)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileLine {
    pub label: &'static str,
    /// One per choice, in the choices' order.
    pub says: Vec<&'static str>,
    /// What `config.yml` or the environment keeps of it, which no profile writes.
    pub locked: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileView {
    pub choices: Vec<ProfileChoice>,
    pub picked: ProfileChoice,
    pub lines: Vec<ProfileLine>,
}

fn kept(value: &str) -> String {
    match serde_json::from_str::<Value>(value) {
        Ok(Value::Bool(true)) => "On".to_owned(),
        Ok(Value::Bool(false)) => "Off".to_owned(),
        Ok(Value::String(word)) => word,
        _ => value.to_owned(),
    }
}

fn locked_of(settings: &ConfigSettings, line: &Line) -> Option<String> {
    let held: Vec<(&Key, &ConfigSetting)> = line
        .keys
        .iter()
        .filter_map(|key| Some((key, entry(settings, key.path).filter(|held| locked(held))?)))
        .collect();
    // config.yml is named when any of them is its
    let by = held
        .iter()
        .find(|(_, held)| held.line.is_some())
        .or_else(|| held.first())
        .map_or("", |(_, held)| locked_by(held));
    let values: Vec<String> = held
        .iter()
        .map(|(key, held)| {
            [key.short, &kept(&held.value)]
                .join(" ")
                .trim_start()
                .to_owned()
        })
        .collect();

    (!values.is_empty()).then(|| format!("Locked by {by}: {}", values.join(", ")))
}

fn view(settings: &ConfigSettings, picked: Option<ProfileChoice>, next_major: bool) -> ProfileView {
    let fits = preselected(settings);
    let choices: Vec<ProfileChoice> = RiskProfile::ALL
        .into_iter()
        .map(ProfileChoice::Profile)
        .chain((fits == ProfileChoice::Keep).then_some(ProfileChoice::Keep))
        .collect();
    let lines = LINES
        .iter()
        .map(|line| {
            let comments_wait = next_major && line.keys.iter().any(|key| key.path == COMMENT_MODE);
            let says = choices
                .iter()
                .map(|choice| match choice {
                    ProfileChoice::Profile(RiskProfile::Careful) => line.says[0],
                    ProfileChoice::Profile(RiskProfile::Standard) if comments_wait => line.says[0],
                    ProfileChoice::Profile(RiskProfile::Standard) => line.says[1],
                    ProfileChoice::Profile(RiskProfile::HandsOff) => line.says[2],
                    ProfileChoice::Keep => "As now",
                })
                .collect();

            ProfileLine {
                label: line.label,
                says,
                locked: locked_of(settings, line),
            }
        })
        .collect();

    ProfileView {
        picked: picked.unwrap_or(fits),
        choices,
        lines,
    }
}

/// The table to draw, with `picked` or the preselected choice.
#[must_use]
pub fn profile_view(settings: &ConfigSettings, picked: Option<ProfileChoice>) -> ProfileView {
    view(settings, picked, ob_channel::next_major())
}

/// The batch `settings-save` takes for the choice; none for one that writes nothing.
#[must_use]
pub fn profile_changes(settings: &ConfigSettings, picked: Option<ProfileChoice>) -> Option<Value> {
    let ProfileChoice::Profile(profile) = picked.unwrap_or_else(|| preselected(settings)) else {
        return None;
    };
    let changes: Vec<Value> = open_keys(settings)
        .map(|(key, _)| {
            std::iter::once(("key", json!(key.path)))
                .chain(written(profile, key).map(|value| ("value", value)))
                .map(|(name, held)| (name.to_owned(), held))
                .collect::<Map<_, _>>()
                .into()
        })
        .collect();

    (!changes.is_empty()).then_some(Value::Array(changes))
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    fn set(key: &str, value: &str, source: ConfigSource, line: Option<u32>) -> ConfigSetting {
        ConfigSetting {
            key: key.to_owned(),
            value: value.to_owned(),
            source,
            line,
            per_repo: true,
            restart: false,
        }
    }

    fn holding(settings: Vec<ConfigSetting>) -> ConfigSettings {
        ConfigSettings {
            settings,
            ..ConfigSettings::default()
        }
    }

    fn app(key: &str, value: &str) -> ConfigSetting {
        set(key, value, ConfigSource::App, None)
    }

    #[test]
    fn hands_off_writes_every_key_and_standard_resets_them() {
        let none = holding(Vec::new());
        let changes = |profile| {
            profile_changes(&none, Some(ProfileChoice::Profile(profile)))
                .map(|batch| batch.to_string())
        };

        assert_eq!(
            (
                changes(RiskProfile::HandsOff),
                changes(RiskProfile::Standard)
            ),
            (
                Some(
                    concat!(
                        r#"[{"key":"defaults.agent.local-review","value":false},"#,
                        r#"{"key":"defaults.agent.approvals.comments","value":false},"#,
                        r#"{"key":"defaults.agent.approvals.agent-files","value":false},"#,
                        r#"{"key":"defaults.agent.approvals.readmes","value":false},"#,
                        r#"{"key":"defaults.agent.approvals.docs","value":false},"#,
                        r#"{"key":"defaults.loop.approve","value":"auto"},"#,
                        r#"{"key":"defaults.agent.pr-open","value":"ready-on-green"},"#,
                        r#"{"key":"watch.automerge","value":true},"#,
                        r#"{"key":"defaults.agent.auto-merge","value":false},"#,
                        r#"{"key":"defaults.comments.mode","value":"all"}]"#
                    )
                    .to_owned()
                ),
                Some(
                    concat!(
                        r#"[{"key":"defaults.agent.local-review"},"#,
                        r#"{"key":"defaults.agent.approvals.comments"},"#,
                        r#"{"key":"defaults.agent.approvals.agent-files"},"#,
                        r#"{"key":"defaults.agent.approvals.readmes"},"#,
                        r#"{"key":"defaults.agent.approvals.docs"},"#,
                        r#"{"key":"defaults.loop.approve"},"#,
                        r#"{"key":"defaults.agent.pr-open"},"#,
                        r#"{"key":"watch.automerge"},"#,
                        r#"{"key":"defaults.agent.auto-merge"},"#,
                        r#"{"key":"defaults.comments.mode"}]"#
                    )
                    .to_owned()
                ),
            )
        );
    }

    #[test]
    fn the_watch_switch_config_sets_locks_local_review() {
        let held = holding(vec![set(
            "watch.local-review",
            "true",
            ConfigSource::Config,
            Some(3),
        )]);
        let batch = profile_changes(&held, Some(ProfileChoice::Profile(RiskProfile::HandsOff)))
            .map_or_default(|batch| batch.to_string());

        assert_eq!(batch.contains("agent.local-review"), false);
    }

    #[test]
    fn a_locked_key_is_shown_and_left_out_of_the_batch() {
        let held = holding(vec![
            set("agent.local-review", "true", ConfigSource::Config, Some(3)),
            set("defaults.loop.approve", "\"ask\"", ConfigSource::Env, None),
        ]);
        let view = view(&held, None, false);
        let batch = profile_changes(&held, Some(ProfileChoice::Profile(RiskProfile::HandsOff)))
            .map_or_default(|batch| batch.to_string());

        assert_eq!(
            (
                batch.contains("local-review"),
                batch.contains("loop.approve"),
                batch.contains("watch.automerge"),
                view.lines
                    .iter()
                    .filter_map(|line| line.locked.clone())
                    .collect::<Vec<_>>(),
            ),
            (
                false,
                false,
                true,
                vec![
                    "Locked by config.yml: On".to_owned(),
                    "Locked by the environment: ask".to_owned(),
                ]
            )
        );
    }

    #[rstest::rstest]
    #[case::nothing_set(Vec::new(), RiskProfile::Standard)]
    #[case::careful(
        vec![
            app("defaults.agent.local-review", "true"),
            app("defaults.agent.approvals.comments", "true"),
            app("defaults.agent.approvals.agent-files", "true"),
            app("defaults.agent.approvals.readmes", "true"),
            app("defaults.agent.approvals.docs", "true"),
            app("defaults.loop.approve", "\"ask\""),
            app("defaults.agent.pr-open", "\"draft\""),
            app("watch.automerge", "false"),
            app("defaults.agent.auto-merge", "false"),
            app("defaults.comments.mode", "\"proposal\""),
        ],
        RiskProfile::Careful
    )]
    fn the_profile_the_values_are_is_preselected(
        #[case] settings: Vec<ConfigSetting>,
        #[case] want: RiskProfile,
    ) {
        let view = view(&holding(settings), None, false);

        assert_eq!(
            (view.picked, view.choices.len()),
            (ProfileChoice::Profile(want), 3)
        );
    }

    #[test]
    fn values_of_no_profile_are_kept_and_nothing_is_written() {
        let held = holding(vec![app("watch.automerge", "false")]);
        let view = view(&held, None, false);

        assert_eq!(
            (
                view.picked,
                view.choices.len(),
                profile_changes(&held, None)
            ),
            (ProfileChoice::Keep, 4, None)
        );
    }

    #[rstest::rstest]
    #[case::now(false, "Posted")]
    #[case::next_major(true, "You approve drafts")]
    fn standard_says_what_the_comment_default_is(#[case] next_major: bool, #[case] want: &str) {
        let view = view(&holding(Vec::new()), None, next_major);

        assert_eq!(view.lines.last().map(|line| line.says[1]), Some(want));
    }
}
