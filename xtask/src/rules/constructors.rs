//! `fallible-new` and `conversion-fn`: conversions are trait impls, and a type that must be parsed
//! has no infallible-looking constructor.

use std::collections::BTreeSet;

use syn::visit::Visit;
use syn::{ImplItem, ItemFn, ItemImpl};

use crate::Violation;
use crate::source::{SourceFile, is_pub, line_of, type_name};

/// Rule id: a type with `TryFrom` or `FromStr` also has `pub fn new`.
pub const FALLIBLE_NEW: &str = "fallible-new";
/// Rule id: a free `parse_*`, `to_*` or `from_*` function.
pub const CONVERSION_FN: &str = "conversion-fn";

/// Runs both rules over every file of one crate (the fallible set is crate-wide).
#[must_use]
pub fn check(files: &[SourceFile]) -> Vec<Violation> {
    let mut fallible = Collect(BTreeSet::new());
    for file in files {
        fallible.visit_file(file.ast());
    }
    let mut out = Vec::new();
    for file in files {
        let mut finder = Finder {
            file,
            fallible: &fallible.0,
            out: Vec::new(),
        };
        finder.visit_file(file.ast());
        out.append(&mut finder.out);
    }
    out
}

struct Collect(BTreeSet<String>);

impl<'ast> Visit<'ast> for Collect {
    fn visit_item_impl(&mut self, i: &'ast ItemImpl) {
        let parsed = i
            .trait_
            .as_ref()
            .and_then(|(_, path, _)| path.segments.last());
        if parsed.is_some_and(|segment| segment.ident == "TryFrom" || segment.ident == "FromStr") {
            self.0.extend(type_name(&i.self_ty));
        }
    }
}

struct Finder<'a> {
    file: &'a SourceFile,
    fallible: &'a BTreeSet<String>,
    out: Vec<Violation>,
}

impl<'ast> Visit<'ast> for Finder<'_> {
    fn visit_item_impl(&mut self, i: &'ast ItemImpl) {
        let Some(name) = type_name(&i.self_ty)
            .filter(|type_ident| i.trait_.is_none() && self.fallible.contains(type_ident))
        else {
            return;
        };
        for item in &i.items {
            if let ImplItem::Fn(method) = item
                && is_pub(&method.vis)
                && method.sig.ident == "new"
                && !self.file.allowed(FALLIBLE_NEW, line_of(method))
            {
                self.out.push(Violation::new(
                        self.file.path(),
                        line_of(&method.sig.ident),
                        FALLIBLE_NEW,
                        format!("{name} has TryFrom or FromStr, so it has no `pub fn new`; build it by parsing"),
                    ));
            }
        }
    }

    fn visit_item_fn(&mut self, func: &'ast ItemFn) {
        let name = func.sig.ident.to_string();
        let prefixed = ["parse_", "to_", "from_"]
            .iter()
            .any(|prefix| name.starts_with(prefix));
        if is_pub(&func.vis) && prefixed && !self.file.allowed(CONVERSION_FN, line_of(func)) {
            self.out.push(Violation::new(
                self.file.path(),
                line_of(&func.sig.ident),
                CONVERSION_FN,
                format!("{name}: implement FromStr, From, TryFrom, AsRef or Display instead of a free conversion function"),
            ));
        }
    }
}
