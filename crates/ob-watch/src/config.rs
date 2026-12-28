use regress::Regex;
use serde_json::Value;

use crate::cause::{Cause, CauseKind};

#[derive(Debug, Clone, Copy)]
pub struct NudgeConfig {
    /// Idle workspaces with needs are nudged.
    pub enabled: bool,
    /// Minutes before the same need-set is resent.
    pub cooldown_minutes: u64,
    /// Sends of one need-set before the PR is flagged.
    pub max: u64,
    /// A nudge thaws an iceboxed workspace.
    pub thaw: bool,
}

/// How the conversation of a reopened agent starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Session {
    Fresh,
    /// The workspace's last conversation.
    Resume,
}

/// One [`Session`] per wake type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sessions {
    pub conflict: Session,
    pub ci: Session,
    pub review: Session,
    /// A wait or a block that ended.
    pub wait: Session,
}

impl Sessions {
    fn from_json(set: &Value) -> Self {
        let of = |key: &str, default: Session| match set.get(key).and_then(Value::as_str) {
            Some("fresh") => Session::Fresh,
            Some("resume") => Session::Resume,
            _ => default,
        };

        Self {
            conflict: of("conflict", Session::Fresh),
            ci: of("ci", Session::Resume),
            review: of("review", Session::Resume),
            wait: of("wait", Session::Resume),
        }
    }

    /// Whether an agent reopened for `causes` continues its last conversation: any cause that resumes wins.
    #[must_use]
    pub fn resumes(&self, causes: &[Cause]) -> bool {
        causes.is_empty()
            || causes.iter().any(|cause| {
                let session = match cause.kind {
                    CauseKind::Retarget => Session::Resume,
                    CauseKind::Conflict => self.conflict,
                    CauseKind::Ci => self.ci,
                    CauseKind::Review => self.review,
                };

                session == Session::Resume
            })
    }
}

#[derive(Debug, Clone)]
pub struct WatchConfig {
    pub enabled: bool,
    /// Idle minutes before a watched workspace is removed.
    pub idle_minutes: u64,
    /// Logins whose reviews and comments are feedback.
    pub bots: Vec<Regex>,
    pub nudge: NudgeConfig,
    /// Hours a draft waits after its last push.
    pub draft_hold_hours: i64,
    /// Checks also red on the default branch do not trigger.
    pub skip_main_red: bool,
    /// A conflicting branch that merges cleanly here is pushed without an agent.
    pub auto_sync: bool,
    pub sessions: Sessions,
}

impl WatchConfig {
    /// From camel-cased `RootLayers::to_json()["watch"]`; a missing or odd key reads as default.
    #[must_use]
    pub fn from_json(json: &Value) -> Self {
        let flag =
            |key: &str, default: bool| json.get(key).and_then(Value::as_bool).unwrap_or(default);
        let count =
            |key: &str, default: u64| json.get(key).and_then(Value::as_u64).unwrap_or(default);
        let bots = json
            .get("bots")
            .and_then(Value::as_array)
            .map_or_else(Vec::new, |list| {
                list.iter()
                    .filter_map(|bot| {
                        let source = bot.get("regex")?.as_str()?;
                        let flags = bot.get("flags").and_then(Value::as_str).unwrap_or("");
                        Regex::with_flags(source, flags).ok()
                    })
                    .collect()
            });
        Self {
            enabled: flag("enabled", true),
            idle_minutes: count("idleMinutes", 10),
            bots,
            nudge: NudgeConfig {
                enabled: flag("nudge", true),
                cooldown_minutes: count("nudgeCooldownMinutes", 30),
                max: count("nudgeMax", 3),
                thaw: flag("nudgeThaw", false),
            },
            draft_hold_hours: json
                .get("draftHoldHours")
                .and_then(Value::as_i64)
                .unwrap_or(24),
            skip_main_red: flag("skipMainRed", true),
            auto_sync: flag("autoSync", false),
            sessions: Sessions::from_json(json.get("session").unwrap_or(&Value::Null)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use serde_json::json;

    #[test]
    fn reads_the_root_layers_shape() {
        let config = WatchConfig::from_json(&json!({
            "enabled": false, "idleMinutes": 5, "nudge": false, "nudgeCooldownMinutes": 7, "nudgeMax": 2,
            "nudgeThaw": true, "draftHoldHours": 0, "skipMainRed": false,
            "bots": [{ "regex": "^coderabbitai$", "flags": "i" }, { "regex": "(", "flags": "" }]
        }));
        assert_eq!(
            (
                config.enabled,
                config.idle_minutes,
                config.nudge.enabled,
                config.nudge.cooldown_minutes,
                config.nudge.max,
                config.nudge.thaw,
                config.draft_hold_hours,
                config.skip_main_red,
                config.bots.len()
            ),
            (false, 5, false, 7, 2, true, 0, false, 1)
        );
        assert_eq!(config.bots[0].find("CodeRabbitAI").is_some(), true);
    }

    #[rstest]
    #[case::conflict("{}", &[CauseKind::Conflict], false)]
    #[case::conflict_and_ci("{}", &[CauseKind::Conflict, CauseKind::Ci], true)]
    #[case::review("{}", &[CauseKind::Review], true)]
    #[case::retarget("{}", &[CauseKind::Retarget], true)]
    #[case::no_cause("{}", &[], true)]
    #[case::fresh_ci(r#"{"ci":"fresh"}"#, &[CauseKind::Conflict, CauseKind::Ci], false)]
    #[case::conflict_set_to_resume(r#"{"conflict":"resume"}"#, &[CauseKind::Conflict], true)]
    fn any_cause_that_resumes_wins(
        #[case] set: &str,
        #[case] kinds: &[CauseKind],
        #[case] resumes: bool,
    ) {
        let set: Value = serde_json::from_str(set).unwrap();
        let config = WatchConfig::from_json(&json!({ "session": set }));
        let causes: Vec<Cause> = kinds
            .iter()
            .map(|&kind| Cause {
                kind,
                repo: "o/r".to_owned(),
                pr: 7,
            })
            .collect();

        assert_eq!(config.sessions.resumes(&causes), resumes);
    }

    #[test]
    fn missing_keys_read_as_the_defaults() {
        let config = WatchConfig::from_json(&json!({}));
        assert_eq!(
            (
                config.enabled,
                config.idle_minutes,
                config.nudge.cooldown_minutes,
                config.nudge.max,
                config.draft_hold_hours,
                config.skip_main_red
            ),
            (true, 10, 30, 3, 24, true)
        );
        assert!(!config.auto_sync);
        assert_eq!(
            config.sessions,
            Sessions {
                conflict: Session::Fresh,
                ci: Session::Resume,
                review: Session::Resume,
                wait: Session::Resume,
            }
        );
    }
}
