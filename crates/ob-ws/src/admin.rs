//! The system prompt appended to an admin workspace's Claude (`adminPrompt` in `src/admin.ts`), from `admin_prompt.md`.

const PROMPT: &str = include_str!("admin_prompt.md");

/// Appended to the agent's system prompt in an admin workspace.
#[must_use]
pub fn admin_prompt() -> &'static str {
    PROMPT.trim_end()
}
