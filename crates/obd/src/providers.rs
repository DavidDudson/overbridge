//! The providers `obd` links, in the order output follows.

use ob_provider::Registry;

pub const PROVIDERS: Registry = Registry::new(&[
    ob_provider_rust::PROVIDER,
    ob_provider_nx::PROVIDER,
    ob_provider_typescript::PROVIDER,
    ob_provider_git_hooks::PROVIDER,
]);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_is_a_valid_registry() {
        assert_eq!(PROVIDERS.check(), Ok(()));
    }
}
