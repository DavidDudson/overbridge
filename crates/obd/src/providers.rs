//! The providers `obd` links, in the order output follows.

use ob_lang::Languages as DiffLanguages;
use ob_prlist::Bots;
use ob_provider::Registry;
use ob_refresh::worklist_port::WorkListProviders;
use ob_syntax::Languages;
use ob_watch::CiProvider;
use ob_workitem::SyncProviders;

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
pub const DIFF: DiffLanguages = DiffLanguages::new(&[
    ob_provider_rust::DIFF,
    ob_provider_typescript::DIFF,
    ob_provider_languages::DIFF,
]);

/// The review bots, in the order rows and counts list them.
pub const BOTS: Bots = Bots(&[
    ob_provider_copilot_run::BOT,
    ob_provider_coderabbit_run::BOT,
]);

pub const CI: CiProvider = ob_provider_github_actions_run::CI;

pub const WORK: WorkListProviders = &[
    ob_provider_github_issues_run::WORK,
    ob_provider_jira_run::WORK,
];

pub const SYNC: SyncProviders = &[
    ob_provider_github_issues_run::SYNC,
    ob_provider_jira_run::SYNC,
];

/// The languages whose files `obd` parses.
pub const LANGUAGES: Languages = Languages::new(&[
    ob_provider_rust_syntax::RUST,
    ob_provider_typescript_syntax::TYPESCRIPT,
    ob_provider_typescript_syntax::TSX,
]);

/// The extensions the window colours, one list per provider, without linking its grammars.
pub const COLOURED: &[&[&[&str]]] = &[
    ob_provider_rust::COLOURED,
    ob_provider_typescript::COLOURED,
    ob_provider_languages::COLOURED,
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_is_a_valid_registry() {
        assert_eq!(PROVIDERS.check(), Ok(()));
    }
}
