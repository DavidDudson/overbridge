//! Error-shape rules: `panic-allow`, `stringly-error`, `anyhow-in-lib` and `assert-in-src`.
//!
//! Each rule reports one finding per site in non-test code. The sites of a crate are compared with its row in
//! `arch/error-budget.toml`; a crate over its budget gets a summary at its manifest plus every site. The counts
//! may go down, never up without editing the budget in the same reviewed diff.

use std::collections::BTreeSet;

use syn::visit::{self, Visit};
use syn::{
    Attribute, Expr, ExprConst, GenericArgument, ImplItem, ItemFn, ItemImpl, ItemMod, ItemTrait,
    ItemUse, Macro, Path, PathArguments, PathSegment, ReturnType, Signature, TraitItem, Type,
    TypeParamBound, UseTree,
};

use crate::Violation;
use crate::config::ErrorBudget;
use crate::source::{SourceFile, is_cfg_test, line_of};

/// Rule id: an `allow` or `expect` of a panic-family lint outside tests.
pub const PANIC_ALLOW: &str = "panic-allow";
/// Rule id: a function returning `Result<_, String>`, `Result<_, &str>` or `Result<_, Box<dyn Error>>`.
pub const STRINGLY_ERROR: &str = "stringly-error";
/// Rule id: `anyhow` outside a binary's `main.rs`.
pub const ANYHOW_IN_LIB: &str = "anyhow-in-lib";
/// Rule id: a runtime `assert!`-family macro outside tests.
pub const ASSERT_IN_SRC: &str = "assert-in-src";

/// One source rule: its id and the check over one parsed file.
pub type SiteRule = (&'static str, fn(&SourceFile) -> Vec<Violation>);

/// Every rule of this module, in the order they are reported.
pub const RULES: [SiteRule; 4] = [
    (PANIC_ALLOW, panic_allow),
    (STRINGLY_ERROR, stringly_error),
    (ANYHOW_IN_LIB, anyhow_in_lib),
    (ASSERT_IN_SRC, assert_in_src),
];

/// The clippy lints that ban a panic; escaping one in production code is what `panic-allow` counts.
const PANIC_LINTS: [&str; 9] = [
    "clippy::unwrap_used",
    "clippy::expect_used",
    "clippy::panic",
    "clippy::todo",
    "clippy::unimplemented",
    "clippy::unreachable",
    "clippy::indexing_slicing",
    "clippy::string_slice",
    "clippy::get_unwrap",
];

const ASSERT_MACROS: [&str; 6] = [
    "assert",
    "assert_eq",
    "assert_ne",
    "debug_assert",
    "debug_assert_eq",
    "debug_assert_ne",
];

/// Module stems declared as `#[cfg(test)] mod name;`, as `dir/name` paths. The file `dir/name.rs`, `dir/name/mod.rs`
/// and everything under `dir/name/` is test code.
pub fn test_only_modules(files: &[SourceFile]) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for file in files {
        let (dir, stem) = file.path.rsplit_once('/').unwrap_or(("", file.path.as_str()));
        let base = match stem {
            "lib.rs" | "main.rs" | "mod.rs" => dir.to_owned(),
            other => format!("{dir}/{}", other.trim_end_matches(".rs")),
        };
        for item in &file.ast.items {
            if let syn::Item::Mod(m) = item
                && m.content.is_none()
                && is_cfg_test(&m.attrs)
            {
                out.insert(format!("{base}/{}", m.ident));
            }
        }
    }
    out
}

/// True when `path` is a file of one of the `test_only_modules`.
pub fn is_test_file(path: &str, test_only: &BTreeSet<String>) -> bool {
    test_only.iter().any(|stem| {
        path.strip_prefix(stem.as_str())
            .is_some_and(|rest| rest == ".rs" || rest.starts_with('/'))
    })
}

fn is_test_fn(attrs: &[Attribute]) -> bool {
    attrs.iter().any(|a| {
        a.path()
            .segments
            .last()
            .is_some_and(|s| s.ident == "test" || s.ident == "rstest")
    })
}

fn is_binary_entry(path: &str) -> bool {
    path.ends_with("/main.rs") || path.contains("/src/bin/")
}

/// Findings of the crate `krate` for `rule` when they exceed its budget: a summary at `manifest` and each site.
pub fn over_budget(
    krate: &str,
    manifest: &str,
    rule: &'static str,
    sites: Vec<Violation>,
    budget: &ErrorBudget,
) -> Vec<Violation> {
    let allowed = budget.allowed(rule, krate);
    if sites.len() <= allowed {
        return Vec::new();
    }
    let mut out = vec![Violation::new(
        manifest,
        1,
        rule,
        format!(
            "{krate} has {} {rule} sites, budget {allowed}; remove them, or raise the budget in arch/error-budget.toml in this diff",
            sites.len()
        ),
    )];
    out.extend(sites);
    out
}

/// `#[allow]` or `#[expect]` of a panic-family lint in non-test code.
pub fn panic_allow(file: &SourceFile) -> Vec<Violation> {
    struct Finder<'a>(&'a SourceFile, Vec<Violation>);
    impl<'ast> Visit<'ast> for Finder<'_> {
        fn visit_item_mod(&mut self, m: &'ast ItemMod) {
            if !is_cfg_test(&m.attrs) {
                visit::visit_item_mod(self, m);
            }
        }
        fn visit_attribute(&mut self, a: &'ast Attribute) {
            if !(a.path().is_ident("allow") || a.path().is_ident("expect")) {
                return;
            }
            let mut lints = Vec::new();
            let parsed = a.parse_nested_meta(|meta| {
                if meta.input.peek(syn::Token![=]) {
                    meta.value()?.parse::<Expr>()?;
                } else {
                    lints.push(
                        meta.path
                            .segments
                            .iter()
                            .map(|s| s.ident.to_string())
                            .collect::<Vec<_>>()
                            .join("::"),
                    );
                }
                Ok(())
            });
            if parsed.is_err() {
                return;
            }
            for lint in lints.iter().filter(|l| PANIC_LINTS.contains(&l.as_str())) {
                self.1.push(Violation::new(
                    &self.0.path,
                    line_of(a),
                    PANIC_ALLOW,
                    format!("{lint} escape in non-test code; return a typed error or restructure instead"),
                ));
            }
        }
    }
    let mut finder = Finder(file, Vec::new());
    finder.visit_file(&file.ast);
    finder.1
}

fn untyped_error(ty: &Type) -> Option<&'static str> {
    match ty {
        Type::Path(p) => {
            let seg = p.path.segments.last()?;
            if seg.ident == "String" {
                return Some("String");
            }
            if seg.ident == "Box"
                && let PathArguments::AngleBracketed(args) = &seg.arguments
                && args.args.iter().any(|g| {
                    matches!(g, GenericArgument::Type(Type::TraitObject(t))
                        if t.bounds.iter().any(|b| matches!(b, TypeParamBound::Trait(tb)
                            if tb.path.segments.last().is_some_and(|s| s.ident == "Error"))))
                })
            {
                return Some("Box<dyn Error>");
            }
            None
        }
        Type::Reference(r) => {
            matches!(&*r.elem, Type::Path(p) if p.path.is_ident("str")).then_some("&str")
        }
        _ => None,
    }
}

fn stringly_in(sig: &Signature) -> Option<&'static str> {
    struct Finder(Option<&'static str>);
    impl<'ast> Visit<'ast> for Finder {
        fn visit_path_segment(&mut self, s: &'ast PathSegment) {
            if s.ident == "Result"
                && let PathArguments::AngleBracketed(args) = &s.arguments
            {
                let mut types = args.args.iter().filter_map(|g| match g {
                    GenericArgument::Type(t) => Some(t),
                    _ => None,
                });
                if let (Some(_), Some(err)) = (types.next(), types.next())
                    && self.0.is_none()
                {
                    self.0 = untyped_error(err);
                }
            }
            visit::visit_path_segment(self, s);
        }
    }
    let ReturnType::Type(_, ty) = &sig.output else {
        return None;
    };
    let mut finder = Finder(None);
    finder.visit_type(ty);
    finder.0
}

/// A function in non-test code whose error type is a string or a boxed `dyn Error`.
pub fn stringly_error(file: &SourceFile) -> Vec<Violation> {
    struct Finder<'a>(&'a SourceFile, Vec<Violation>);
    impl Finder<'_> {
        fn check(&mut self, sig: &Signature) {
            if let Some(kind) = stringly_in(sig) {
                self.1.push(Violation::new(
                    &self.0.path,
                    line_of(&sig.ident),
                    STRINGLY_ERROR,
                    format!(
                        "{} returns Result<_, {kind}>; return a thiserror enum from the crate's error.rs",
                        sig.ident
                    ),
                ));
            }
        }
    }
    impl<'ast> Visit<'ast> for Finder<'_> {
        fn visit_item_mod(&mut self, m: &'ast ItemMod) {
            if !is_cfg_test(&m.attrs) {
                visit::visit_item_mod(self, m);
            }
        }
        fn visit_item_fn(&mut self, f: &'ast ItemFn) {
            if !is_test_fn(&f.attrs) {
                self.check(&f.sig);
            }
        }
        fn visit_item_impl(&mut self, i: &'ast ItemImpl) {
            for item in &i.items {
                if let ImplItem::Fn(m) = item
                    && i.trait_.is_none()
                    && !is_test_fn(&m.attrs)
                {
                    self.check(&m.sig);
                }
            }
        }
        fn visit_item_trait(&mut self, t: &'ast ItemTrait) {
            for item in &t.items {
                if let TraitItem::Fn(m) = item {
                    self.check(&m.sig);
                }
            }
        }
    }
    let mut finder = Finder(file, Vec::new());
    finder.visit_file(&file.ast);
    finder.1
}

/// `anyhow` in a file that is not a binary entry point.
pub fn anyhow_in_lib(file: &SourceFile) -> Vec<Violation> {
    if is_binary_entry(&file.path) {
        return Vec::new();
    }
    struct Finder<'a>(&'a SourceFile, Vec<Violation>);
    impl Finder<'_> {
        fn hit(&mut self, line: usize) {
            self.1.push(Violation::new(
                &self.0.path,
                line,
                ANYHOW_IN_LIB,
                "anyhow outside a binary's main.rs; use the crate's thiserror enum",
            ));
        }
    }
    impl<'ast> Visit<'ast> for Finder<'_> {
        fn visit_item_mod(&mut self, m: &'ast ItemMod) {
            if !is_cfg_test(&m.attrs) {
                visit::visit_item_mod(self, m);
            }
        }
        fn visit_item_use(&mut self, u: &'ast ItemUse) {
            if let UseTree::Path(p) = &u.tree
                && p.ident == "anyhow"
            {
                self.hit(line_of(u));
            }
        }
        fn visit_path(&mut self, p: &'ast Path) {
            if p.segments.first().is_some_and(|s| s.ident == "anyhow") {
                self.hit(line_of(p));
            }
            visit::visit_path(self, p);
        }
    }
    let mut finder = Finder(file, Vec::new());
    finder.visit_file(&file.ast);
    finder.1
}

/// `assert!`, `assert_eq!`, `debug_assert!` and friends outside tests; a `const { assert!(..) }` block is a compile-time check and passes.
pub fn assert_in_src(file: &SourceFile) -> Vec<Violation> {
    struct Finder<'a>(&'a SourceFile, Vec<Violation>);
    impl<'ast> Visit<'ast> for Finder<'_> {
        fn visit_item_mod(&mut self, m: &'ast ItemMod) {
            if !is_cfg_test(&m.attrs) {
                visit::visit_item_mod(self, m);
            }
        }
        fn visit_item_fn(&mut self, f: &'ast ItemFn) {
            if !is_test_fn(&f.attrs) {
                visit::visit_item_fn(self, f);
            }
        }
        fn visit_expr_const(&mut self, _: &'ast ExprConst) {}
        fn visit_macro(&mut self, m: &'ast Macro) {
            if let Some(name) = m.path.segments.last().map(|s| s.ident.to_string())
                && ASSERT_MACROS.contains(&name.as_str())
            {
                self.1.push(Violation::new(
                    &self.0.path,
                    line_of(&m.path),
                    ASSERT_IN_SRC,
                    format!("{name}! outside tests panics at runtime; return a typed error, or use const {{ assert!(..) }} for a compile-time check"),
                ));
            }
            visit::visit_macro(self, m);
        }
    }
    let mut finder = Finder(file, Vec::new());
    finder.visit_file(&file.ast);
    finder.1
}
