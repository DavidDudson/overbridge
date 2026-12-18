//! `expect-budget`: the count of `#[expect]` attributes and `// arch-allow` comments in a crate may go
//! down but never up without editing `arch/expect-budget.toml` in the same reviewed diff.

use syn::Attribute;
use syn::visit::Visit;

use crate::Violation;
use crate::config::ExpectBudget;
use crate::source;

/// Rule id.
pub const RULE: &str = "expect-budget";

/// Escapes in one file: `#[expect(...)]` attributes plus `// arch-allow(...)` comments.
#[must_use]
pub fn count(file: &source::File) -> usize {
    struct Counter(usize);
    impl<'ast> Visit<'ast> for Counter {
        fn visit_attribute(&mut self, attribute: &'ast Attribute) {
            if attribute.path().is_ident("expect") {
                self.0 = self.0.saturating_add(1);
            }
        }
    }
    let mut counter = Counter(0);
    counter.visit_file(file.ast());
    counter.0.saturating_add(file.allow_count())
}

/// Compares a crate's total against its budget; `manifest` is where the finding is reported.
#[must_use]
pub fn check(
    krate: &str,
    manifest: &str,
    found: usize,
    budget: &ExpectBudget,
) -> Option<Violation> {
    let allowed = budget.budget.get(krate).copied().unwrap_or(0);
    (found > allowed).then(|| {
        Violation::new(
            manifest,
            1,
            RULE,
            format!(
                "{krate} has {found} #[expect] or arch-allow escapes, budget {allowed}; remove one, or raise the budget in arch/expect-budget.toml in this diff"
            ),
        )
    })
}
