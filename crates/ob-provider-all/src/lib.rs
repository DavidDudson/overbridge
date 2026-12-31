//! The registry tests of engine crates use: they take it as a dev-dependency and name no provider.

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
