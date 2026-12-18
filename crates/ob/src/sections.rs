//! The config sections this build links, in one list. A crate that gains a section adds one line here
//! and blesses the generated files (`docs/config-sections.md`).

use ob_checkq::config::CheckqSection;
use ob_cli::{Registry, SectionInfo};

/// Every section, in the order `config show` prints them.
#[must_use]
pub fn all() -> Vec<SectionInfo> {
    vec![SectionInfo::of::<CheckqSection>()]
}

/// The registry over [`all`].
#[must_use]
pub fn registry() -> Registry {
    Registry::new(&all())
}
