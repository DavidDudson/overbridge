//! What the window links of the providers: the facts, in the order output follows, and how each language's files are
//! coloured.

use ob_provider::Registry;
use ob_syntax::Highlights;

pub(crate) const PROVIDERS: Registry = ob_provider::registry![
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

pub(crate) const HIGHLIGHTS: Highlights = Highlights::new(&[
    ob_provider_rust_syntax::HIGHLIGHTS,
    ob_provider_typescript_highlight::HIGHLIGHTS,
    ob_provider_languages_highlight::HIGHLIGHTS,
]);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_is_a_valid_registry() {
        assert_eq!(PROVIDERS.check(), Ok(()));
    }
}
