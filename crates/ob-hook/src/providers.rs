//! The providers `ob-hook` links, in the order output follows.

use ob_provider::Registry;

pub const PROVIDERS: Registry = Registry::new(&[ob_provider_copilot::PROVIDER]);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_is_a_valid_registry() {
        assert_eq!(PROVIDERS.check(), Ok(()));
    }

    #[test]
    fn the_guard_is_told_which_bot_reviewers_to_refuse() {
        assert_eq!(PROVIDERS.bot_reviewers().collect::<Vec<_>>(), ["copilot"]);
    }
}
