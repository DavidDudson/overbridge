use regress::Regex;
use serde_json::Value;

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

#[derive(Debug, Clone, Copy)]
pub struct OnConflict {
    /// A reopened agent starts a new conversation, not the workspace's last one.
    pub fresh_session: bool,
    /// A branch that merges cleanly here is pushed without an agent.
    pub auto_sync: bool,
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
    pub on_conflict: OnConflict,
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
            on_conflict: OnConflict {
                fresh_session: flag("freshConflictSession", true),
                auto_sync: flag("autoSync", false),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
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
        assert_eq!(
            (
                config.on_conflict.fresh_session,
                config.on_conflict.auto_sync
            ),
            (true, false)
        );
    }
}
