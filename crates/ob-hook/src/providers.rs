//! The providers `ob-hook` links, in the order output follows.

use ob_provider::Registry;

pub const PROVIDERS: Registry = Registry::new(&[]);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_is_a_valid_registry() {
        assert_eq!(PROVIDERS.check(), Ok(()));
    }
}
