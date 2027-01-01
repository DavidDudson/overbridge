//! The providers `ob-hook` links, in the order output follows.

use ob_provider::Registry;

pub const PROVIDERS: Registry = ob_provider::registry![
    ob_provider_rust::PROVIDER,
    ob_provider_typescript::PROVIDER,
    ob_provider_nx::PROVIDER,
    ob_provider_js_package_managers::PROVIDER,
    ob_provider_github::PROVIDER,
    ob_provider_github_issues::PROVIDER,
    ob_provider_github_actions::PROVIDER,
    ob_provider_jira::PROVIDER,
    ob_provider_copilot::PROVIDER,
    ob_provider_coderabbit::PROVIDER,
    ob_provider_git_hooks::PROVIDER,
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_guard_links_every_default_checked_program() {
        assert_eq!(PROVIDERS.require_check().len(), 21);
    }

    #[test]
    fn the_list_is_a_valid_registry() {
        assert_eq!(PROVIDERS.check(), Ok(()));
    }

    #[test]
    fn the_guard_is_told_which_bot_reviewers_to_refuse() {
        assert_eq!(PROVIDERS.bot_reviewers().collect::<Vec<_>>(), ["copilot"]);
    }
}
