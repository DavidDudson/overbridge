//! The providers `ob` links, in the order output follows.

use ob_provider::Registry;
use ob_refresh::top_port::TopProviders;
use ob_refresh::worklist_link::LinkProviders;
use ob_refresh::worklist_port::WorkListProviders;
use ob_tickets::{ReplyProvider, StatusProvider};
use ob_watch::CiProvider;
use ob_work::ItemProviders;

pub const PROVIDERS: Registry = Registry::new(&[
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
]);

pub const CI: CiProvider = ob_provider_github_actions_run::CI;

pub const TOP: TopProviders = &[
    ob_provider_github_issues_run::TOP,
    ob_provider_jira_run::TOP,
];

pub const WORK: WorkListProviders = &[
    ob_provider_github_issues_run::WORK,
    ob_provider_jira_run::WORK,
];

pub const ITEMS: ItemProviders = &[
    ob_provider_github_issues_run::ITEMS,
    ob_provider_jira_run::ITEMS,
];

pub const LINKS: LinkProviders = &[
    ob_provider_github_issues_run::LINK,
    ob_provider_jira_run::LINK,
];

pub const REPLIES: &[ReplyProvider] = &[ob_provider_jira_run::REPLY];

pub const TRACKERS: &[StatusProvider] = &[
    ob_provider_github_issues_run::STATUS,
    ob_provider_jira_run::STATUS,
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_is_a_valid_registry() {
        assert_eq!(PROVIDERS.check(), Ok(()));
    }
}
