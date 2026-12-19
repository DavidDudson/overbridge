//! The system prompt appended to an admin workspace's Claude (`adminPrompt` in `src/admin.ts`), from `admin_prompt.md`.

const PROMPT: &str = include_str!("admin_prompt.md");

/// Every admin workspace's name starts with this, so the tab says what it is.
const ADMIN_PREFIX: &str = "admin-";

/// The workspace name for `name`: `admin-<name>`, unless it already starts with `admin-`.
#[must_use]
pub fn admin_name(name: &str) -> String {
    if name.starts_with(ADMIN_PREFIX) {
        name.to_owned()
    } else {
        format!("{ADMIN_PREFIX}{name}")
    }
}

/// Appended to the agent's system prompt in an admin workspace.
#[must_use]
pub fn admin_prompt() -> &'static str {
    PROMPT.trim_end()
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    #[test]
    fn the_brief_keeps_its_secrets_and_approval_rules() {
        let brief = admin_prompt();

        assert!(brief.contains("secrets"));
        assert!(brief.contains("cannot approve"));
    }

    #[test]
    fn a_name_gets_the_prefix_once() {
        assert_eq!(admin_name("home"), "admin-home");
        assert_eq!(admin_name("admin-x"), "admin-x");
        assert_eq!(admin_name(""), "admin-");
    }
}
