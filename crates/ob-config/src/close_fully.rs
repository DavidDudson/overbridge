//! `agent.close-fully`: whether a PR must close its item and file its gaps as follow-up tickets, and why.

use serde_json::Value;

/// Where the effective value came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloseSource {
    /// `agent.close-fully` set in a repo, owner or root layer.
    Config,
    /// Unset: the role on the repo decided (ADMIN).
    Role,
    /// Unset and the role is not ADMIN.
    RoleNotOwner,
    /// Unset and the role could not be read.
    RoleUnknown,
}

/// The effective rule and the reason to show in `status`, `doctor` and the agent prompt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CloseFully {
    pub on: bool,
    pub source: CloseSource,
    pub reason: String,
}

/// Resolve the rule: an explicit setting wins, else the viewer's permission (`ADMIN` is on; every other role, or none, is off).
pub fn close_fully(explicit: Option<bool>, permission: Option<&str>) -> CloseFully {
    if let Some(on) = explicit {
        return CloseFully {
            on,
            source: CloseSource::Config,
            reason: "agent.close-fully".to_owned(),
        };
    }
    let role = permission.map(str::trim).filter(|text| !text.is_empty());
    match role {
        Some(text) if text.eq_ignore_ascii_case("ADMIN") => CloseFully {
            on: true,
            source: CloseSource::Role,
            reason: "role ADMIN".to_owned(),
        },
        Some(text) => CloseFully {
            on: false,
            source: CloseSource::RoleNotOwner,
            reason: format!("role {}", text.to_ascii_uppercase()),
        },
        None => CloseFully {
            on: false,
            source: CloseSource::RoleUnknown,
            reason: "role unknown".to_owned(),
        },
    }
}

/// The explicit setting in a resolved config, if any layer set it.
pub fn explicit_close_fully(config: &Value) -> Option<bool> {
    config.pointer("/agent/closeFully").and_then(Value::as_bool)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn resolves_by_setting_then_role() {
        let cases: [(Option<bool>, Option<&str>, bool, &str); 8] = [
            (None, Some("ADMIN"), true, "role ADMIN"),
            (None, Some("admin"), true, "role ADMIN"),
            (None, Some("MAINTAIN"), false, "role MAINTAIN"),
            (None, Some("WRITE"), false, "role WRITE"),
            (None, Some(""), false, "role unknown"),
            (None, None, false, "role unknown"),
            (Some(true), Some("WRITE"), true, "agent.close-fully"),
            (Some(false), Some("ADMIN"), false, "agent.close-fully"),
        ];
        for (explicit, role, on, reason) in cases {
            let got = close_fully(explicit, role);
            assert_eq!(
                (got.on, got.reason.as_str()),
                (on, reason),
                "{explicit:?} {role:?}"
            );
        }
    }

    #[test]
    fn reads_the_layered_setting() {
        assert_eq!(
            explicit_close_fully(&json!({"agent": {"closeFully": true}})),
            Some(true)
        );
        assert_eq!(
            explicit_close_fully(&json!({"agent": {"approvals": {"comments": false}}})),
            None
        );
    }
}
