//! The root `watch` block as the tick reads it (`WatchConfig` in `src/project-config.ts`).

use regress::Regex;
use serde_json::Value;

/// What one tick needs of the `watch` settings.
#[derive(Debug, Clone)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "one flag per key of the watch block"
)]
pub struct WatchConfig {
    /// The watch is on.
    pub enabled: bool,
    /// Minutes a watched workspace idles before it is removed.
    pub idle_minutes: u64,
    /// Logins whose reviews and comments are feedback.
    pub bots: Vec<Regex>,
    /// Idle workspaces with needs are nudged.
    pub nudge: bool,
    /// Minutes before the same need-set is sent again.
    pub nudge_cooldown_minutes: u64,
    /// Sends of one need-set before the PR is flagged.
    pub nudge_max: u64,
    /// A nudge thaws an iceboxed workspace.
    pub nudge_thaw: bool,
    /// Hours a draft waits after its last push.
    pub draft_hold_hours: i64,
    /// Red checks that are also red on the default branch do not trigger.
    pub skip_main_red: bool,
}

impl WatchConfig {
    /// From the camel-cased JSON of `RootLayers::to_json()["watch"]`, which always holds every key; a missing or odd one reads as
    /// the default.
    #[must_use]
    pub fn from_json(v: &Value) -> Self {
        let flag = |k: &str, d: bool| v.get(k).and_then(Value::as_bool).unwrap_or(d);
        let count = |k: &str, d: u64| v.get(k).and_then(Value::as_u64).unwrap_or(d);
        let bots = v
            .get("bots")
            .and_then(Value::as_array)
            .map_or_else(Vec::new, |list| {
                list.iter()
                    .filter_map(|b| {
                        let source = b.get("regex")?.as_str()?;
                        let flags = b.get("flags").and_then(Value::as_str).unwrap_or("");
                        Regex::with_flags(source, flags).ok()
                    })
                    .collect()
            });
        Self {
            enabled: flag("enabled", true),
            idle_minutes: count("idleMinutes", 10),
            bots,
            nudge: flag("nudge", true),
            nudge_cooldown_minutes: count("nudgeCooldownMinutes", 30),
            nudge_max: count("nudgeMax", 3),
            nudge_thaw: flag("nudgeThaw", false),
            draft_hold_hours: v
                .get("draftHoldHours")
                .and_then(Value::as_i64)
                .unwrap_or(24),
            skip_main_red: flag("skipMainRed", true),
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
        let c = WatchConfig::from_json(&json!({
            "enabled": false, "idleMinutes": 5, "nudge": false, "nudgeCooldownMinutes": 7, "nudgeMax": 2,
            "nudgeThaw": true, "draftHoldHours": 0, "skipMainRed": false,
            "bots": [{ "regex": "^coderabbitai$", "flags": "i" }, { "regex": "(", "flags": "" }]
        }));
        assert_eq!(
            (
                c.enabled,
                c.idle_minutes,
                c.nudge,
                c.nudge_cooldown_minutes,
                c.nudge_max,
                c.nudge_thaw,
                c.draft_hold_hours,
                c.skip_main_red,
                c.bots.len()
            ),
            (false, 5, false, 7, 2, true, 0, false, 1)
        );
        assert_eq!(c.bots[0].find("CodeRabbitAI").is_some(), true);
    }

    #[test]
    fn missing_keys_read_as_the_defaults() {
        let c = WatchConfig::from_json(&json!({}));
        assert_eq!(
            (
                c.enabled,
                c.idle_minutes,
                c.nudge_cooldown_minutes,
                c.nudge_max,
                c.draft_hold_hours,
                c.skip_main_red
            ),
            (true, 10, 30, 3, 24, true)
        );
    }
}
