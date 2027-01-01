//! The providers `ob` links, in the order output follows.

use ob_check::Planner;
use ob_forge::Forge;
use ob_lang::Languages;
use ob_prlist::Bots;
use ob_provider::Registry;
use ob_refresh::top_port::TopProviders;
use ob_refresh::worklist_link::LinkProviders;
use ob_refresh::worklist_port::WorkListProviders;
use ob_tickets::{ReplyProvider, StatusProvider};
use ob_watch::CiProvider;
use ob_work::ItemProviders;
use ob_work::Reviewers;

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
]
.with_diff(DIFF);

/// How each language's diff is read.
pub const DIFF: Languages = Languages::new(&[
    ob_provider_rust::DIFF,
    ob_provider_typescript::DIFF,
    ob_provider_languages::DIFF,
]);

/// The review bots, in the order rows and counts list them.
pub const BOTS: Bots = Bots(&[
    ob_provider_copilot_run::BOT,
    ob_provider_coderabbit_run::BOT,
]);

/// The build tools of `check`, in the order they claim a repo.
pub const PLANNERS: &[Planner] = &[ob_provider_nx_run::PLANNER, ob_provider_rust_run::PLANNER];

/// The forge port.
pub const FORGE: Forge = ob_provider_github_run::FORGE;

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

/// The reviewers outside the panel, in the order output follows.
pub const REVIEWERS: Reviewers = Reviewers {
    comments: &[ob_provider_copilot_run::REVIEWER],
    local: &[ob_provider_coderabbit_run::REVIEWER],
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_is_a_valid_registry() {
        assert_eq!(PROVIDERS.check(), Ok(()));
    }
}
