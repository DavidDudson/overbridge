//! Error-shape rules: `panic-allow`, `stringly-error`, `anyhow-in-lib` and `assert-in-src`.
//!
//! Each rule finds sites in non-test code. A crate's count is a ceiling in `arch/arch.toml` (`[panic-allow]`,
//! `[stringly-error]`, `[anyhow-in-lib]`, `[assert-in-src]`), checked by `ratchet::check`: over it is a finding, and a
//! ceiling above the real count is a finding too, so the numbers only go down.

use std::collections::BTreeSet;

use syn::punctuated::Punctuated;
use syn::visit::{self, Visit};
use syn::{
    Attribute, Expr, ExprConst, GenericArgument, ImplItem, ImplItemConst, ImplItemFn, ItemConst,
    ItemFn, ItemImpl, ItemMod, ItemStatic, ItemTrait, ItemUse, Macro, Meta, MetaList, Path,
    PathArguments, PathSegment, ReturnType, Signature, Token, TraitItem, Type, TypeParamBound,
    UseTree,
};

use crate::Violation;
use crate::config::{Arch, Ceilings};
use crate::source::{self, is_cfg_test, line_of};

/// Rule id: an `allow` or `expect` of a panic-family lint outside tests.
const PANIC_ALLOW: &str = "panic-allow";
/// Rule id: a function returning `Result<_, String>`, `Result<_, &str>` or `Result<_, Box<dyn Error>>`.
const STRINGLY_ERROR: &str = "stringly-error";
/// Rule id: `anyhow` outside a binary's `main.rs`.
const ANYHOW_IN_LIB: &str = "anyhow-in-lib";
/// Rule id: a runtime `assert!`-family macro outside tests.
const ASSERT_IN_SRC: &str = "assert-in-src";

/// One rule family: the site finder and the `ratchet::check` wording and ceilings for its counts.
#[derive(Debug, Clone, Copy)]
pub struct Family {
    /// Rule id of a crate over its ceiling.
    pub rule: &'static str,
    /// Rule id of a ceiling above the real count.
    pub stale: &'static str,
    /// What is counted, in a sentence.
    pub what: &'static str,
    /// The `arch/arch.toml` table that holds the ceilings.
    pub table: &'static str,
    /// Finds the sites in one parsed file.
    pub check: fn(&source::File) -> Vec<Violation>,
    /// The family's ceilings in the parsed config.
    pub ceilings: fn(&Arch) -> &Ceilings,
}

/// Every family of this module, in the order they are reported.
pub const FAMILIES: [Family; 4] = [
    Family {
        rule: PANIC_ALLOW,
        stale: "panic-allow-stale",
        what: "panic-lint escapes",
        table: "panic-allow.crates",
        check: panic_allow,
        ceilings: |ch| &ch.panic_allow,
    },
    Family {
        rule: STRINGLY_ERROR,
        stale: "stringly-error-stale",
        what: "functions with a string or boxed error",
        table: "stringly-error.crates",
        check: stringly_error,
        ceilings: |ch| &ch.stringly_error,
    },
    Family {
        rule: ANYHOW_IN_LIB,
        stale: "anyhow-in-lib-stale",
        what: "anyhow uses outside main.rs",
        table: "anyhow-in-lib.crates",
        check: anyhow_in_lib,
        ceilings: |ch| &ch.anyhow_in_lib,
    },
    Family {
        rule: ASSERT_IN_SRC,
        stale: "assert-in-src-stale",
        what: "runtime asserts outside tests",
        table: "assert-in-src.crates",
        check: assert_in_src,
        ceilings: |ch| &ch.assert_in_src,
    },
];

/// The first sites of a crate, appended to its over-ceiling finding.
#[must_use]
pub fn detail(sites: &[Violation]) -> String {
    const SHOWN: usize = 8;
    let mut out = String::from("; sites: ");
    out.push_str(
        &sites
            .iter()
            .take(SHOWN)
            .map(|text| format!("{}:{}", text.path, text.line))
            .collect::<Vec<_>>()
            .join(", "),
    );
    if sites.len() > SHOWN {
        out.push_str(", ...");
    }
    out
}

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
#[must_use]
pub fn test_only_modules(files: &[source::File]) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for file in files {
        let (dir, stem) = file
            .path()
            .rsplit_once('/')
            .unwrap_or_else(|| ("", file.path()));
        let base = match stem {
            "lib.rs" | "main.rs" | "mod.rs" => dir.to_owned(),
            other => format!("{dir}/{}", other.trim_end_matches(".rs")),
        };
        for item in &file.ast().items {
            if let syn::Item::Mod(msg) = item
                && msg.content.is_none()
                && is_cfg_test(&msg.attrs)
            {
                out.insert(format!("{base}/{}", msg.ident));
            }
        }
    }
    out
}

/// True when `path` is a file of one of the `test_only_modules`.
#[must_use]
pub fn is_test_file(path: &str, test_only: &BTreeSet<String>) -> bool {
    test_only.iter().any(|stem| {
        path.strip_prefix(stem.as_str())
            .is_some_and(|rest| rest == ".rs" || rest.starts_with('/'))
    })
}

fn is_test_fn(attrs: &[Attribute]) -> bool {
    attrs.iter().any(|arg| {
        arg.path()
            .segments
            .last()
            .is_some_and(|text| text.ident == "test" || text.ident == "rstest")
    })
}

/// A `#[test]` fn or an item behind `#[cfg(test)]`: test code wherever it sits.
fn is_test_item(attrs: &[Attribute]) -> bool {
    is_cfg_test(attrs) || is_test_fn(attrs)
}

/// The lint names of an `allow(..)` or `expect(..)` list; `None` when it does not parse.
fn lint_names(list: &MetaList) -> Option<Vec<String>> {
    let mut lints = Vec::new();
    list.parse_nested_meta(|meta| {
        if meta.input.peek(Token![=]) {
            meta.value()?.parse::<Expr>()?;
        } else {
            lints.push(
                meta.path
                    .segments
                    .iter()
                    .map(|text| text.ident.to_string())
                    .collect::<Vec<_>>()
                    .join("::"),
            );
        }
        Ok(())
    })
    .ok()?;
    Some(lints)
}

/// Lints escaped by `#[allow(..)]`, `#[expect(..)]` or the same inside `#[cfg_attr(cond, ..)]`.
fn escaped_lints(arg: &Attribute) -> Vec<String> {
    let Meta::List(list) = &arg.meta else {
        return Vec::new();
    };
    if list.path.is_ident("allow") || list.path.is_ident("expect") {
        return lint_names(list).unwrap_or_default();
    }
    if !list.path.is_ident("cfg_attr") {
        return Vec::new();
    }
    let Ok(metas) = list.parse_args_with(Punctuated::<Meta, Token![,]>::parse_terminated) else {
        return Vec::new();
    };
    metas
        .iter()
        .skip(1)
        .filter_map(|msg| match msg {
            Meta::List(left) if left.path.is_ident("allow") || left.path.is_ident("expect") => {
                lint_names(left)
            }
            Meta::Path(_) | Meta::List(_) | Meta::NameValue(_) => None,
        })
        .flatten()
        .collect()
}

fn is_binary_entry(path: &str) -> bool {
    path.ends_with("/main.rs") || path.contains("/src/bin/")
}

/// `#[allow]` or `#[expect]` of a panic-family lint in non-test code.
fn panic_allow(file: &source::File) -> Vec<Violation> {
    struct Finder<'a>(&'a source::File, Vec<Violation>);
    impl<'ast> Visit<'ast> for Finder<'_> {
        fn visit_item_mod(&mut self, msg: &'ast ItemMod) {
            if !is_cfg_test(&msg.attrs) {
                visit::visit_item_mod(self, msg);
            }
        }
        fn visit_item_fn(&mut self, func: &'ast ItemFn) {
            if !is_test_item(&func.attrs) {
                visit::visit_item_fn(self, func);
            }
        }
        fn visit_item_impl(&mut self, idx: &'ast ItemImpl) {
            if !is_test_item(&idx.attrs) {
                visit::visit_item_impl(self, idx);
            }
        }
        fn visit_impl_item_fn(&mut self, func: &'ast ImplItemFn) {
            if !is_test_item(&func.attrs) {
                visit::visit_impl_item_fn(self, func);
            }
        }
        fn visit_attribute(&mut self, arg: &'ast Attribute) {
            let lints = escaped_lints(arg);
            for lint in lints
                .iter()
                .filter(|left| PANIC_LINTS.contains(&left.as_str()))
            {
                self.1.push(Violation::new(
                    self.0.path(),
                    line_of(arg),
                    PANIC_ALLOW,
                    format!("{lint} escape in non-test code; return a typed error or restructure instead"),
                ));
            }
        }
    }
    let mut finder = Finder(file, Vec::new());
    finder.visit_file(file.ast());
    finder.1
}

fn untyped_error(ty: &Type) -> Option<&'static str> {
    match ty {
        Type::Path(pred) => {
            let seg = pred.path.segments.last()?;
            if seg.ident == "String" {
                return Some("String");
            }
            if seg.ident == "Box"
                && let PathArguments::AngleBracketed(args) = &seg.arguments
                && args.args.iter().any(|group| {
                    matches!(group, GenericArgument::Type(Type::TraitObject(ticket))
                        if ticket.bounds.iter().any(|second| matches!(second, TypeParamBound::Trait(tb)
                            if tb.path.segments.last().is_some_and(|text| text.ident == "Error"))))
                })
            {
                return Some("Box<dyn Error>");
            }
            None
        }
        Type::Reference(result) => {
            matches!(&*result.elem, Type::Path(pred) if pred.path.is_ident("str")).then_some("&str")
        }
        Type::Array(_)
        | Type::BareFn(_)
        | Type::Group(_)
        | Type::ImplTrait(_)
        | Type::Infer(_)
        | Type::Macro(_)
        | Type::Never(_)
        | Type::Paren(_)
        | Type::Ptr(_)
        | Type::Slice(_)
        | Type::TraitObject(_)
        | Type::Tuple(_)
        | Type::Verbatim(_)
        | _ => None,
    }
}

fn stringly_in(sig: &Signature) -> Option<&'static str> {
    struct Finder(Option<&'static str>);
    impl<'ast> Visit<'ast> for Finder {
        fn visit_path_segment(&mut self, text: &'ast PathSegment) {
            if self.0.is_none() {
                self.0 = result_error(text);
            }
            visit::visit_path_segment(self, text);
        }
    }
    fn result_error(text: &PathSegment) -> Option<&'static str> {
        if text.ident != "Result" {
            return None;
        }
        let PathArguments::AngleBracketed(args) = &text.arguments else {
            return None;
        };
        let mut types = args.args.iter().filter_map(|group| match group {
            GenericArgument::Type(ticket) => Some(ticket),
            GenericArgument::Lifetime(_)
            | GenericArgument::Const(_)
            | GenericArgument::AssocType(_)
            | GenericArgument::AssocConst(_)
            | GenericArgument::Constraint(_)
            | _ => None,
        });
        let (Some(_), Some(err)) = (types.next(), types.next()) else {
            return None;
        };
        untyped_error(err)
    }
    let ReturnType::Type(_, ty) = &sig.output else {
        return None;
    };
    let mut finder = Finder(None);
    finder.visit_type(ty);
    finder.0
}

/// A function in non-test code whose error type is a string or a boxed `dyn Error`.
fn stringly_error(file: &source::File) -> Vec<Violation> {
    struct Finder<'a>(&'a source::File, Vec<Violation>);
    impl Finder<'_> {
        fn check(&mut self, sig: &Signature) {
            if let Some(kind) = stringly_in(sig) {
                self.1.push(Violation::new(
                    self.0.path(),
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
        fn visit_item_mod(&mut self, msg: &'ast ItemMod) {
            if !is_cfg_test(&msg.attrs) {
                visit::visit_item_mod(self, msg);
            }
        }
        fn visit_item_fn(&mut self, func: &'ast ItemFn) {
            if !is_test_item(&func.attrs) {
                self.check(&func.sig);
            }
        }
        fn visit_item_impl(&mut self, idx: &'ast ItemImpl) {
            if is_test_item(&idx.attrs) || idx.trait_.is_some() {
                return;
            }
            let methods = idx.items.iter().filter_map(|item| match item {
                ImplItem::Fn(msg) if !is_test_item(&msg.attrs) => Some(msg),
                ImplItem::Const(_)
                | ImplItem::Fn(_)
                | ImplItem::Type(_)
                | ImplItem::Macro(_)
                | ImplItem::Verbatim(_)
                | _ => None,
            });
            for msg in methods {
                self.check(&msg.sig);
            }
        }
        fn visit_item_trait(&mut self, ticket: &'ast ItemTrait) {
            let methods = ticket.items.iter().filter_map(|item| match item {
                TraitItem::Fn(msg) => Some(msg),
                TraitItem::Const(_)
                | TraitItem::Type(_)
                | TraitItem::Macro(_)
                | TraitItem::Verbatim(_)
                | _ => None,
            });
            for msg in methods {
                self.check(&msg.sig);
            }
        }
    }
    let mut finder = Finder(file, Vec::new());
    finder.visit_file(file.ast());
    finder.1
}

/// True when a `use` tree names `anyhow` at its root: `use anyhow::..`, `use anyhow;`, `use {anyhow::..}`.
fn use_root_is_anyhow(tree: &UseTree) -> bool {
    match tree {
        UseTree::Path(pred) => pred.ident == "anyhow",
        UseTree::Name(count) => count.ident == "anyhow",
        UseTree::Rename(result) => result.ident == "anyhow",
        UseTree::Group(group) => group.items.iter().any(use_root_is_anyhow),
        UseTree::Glob(_) => false,
    }
}

/// `anyhow` in a file that is not a binary entry point.
fn anyhow_in_lib(file: &source::File) -> Vec<Violation> {
    struct Finder<'a>(&'a source::File, Vec<Violation>);
    impl Finder<'_> {
        fn hit(&mut self, line: usize) {
            self.1.push(Violation::new(
                self.0.path(),
                line,
                ANYHOW_IN_LIB,
                "anyhow outside a binary's main.rs; use the crate's thiserror enum",
            ));
        }
    }
    impl<'ast> Visit<'ast> for Finder<'_> {
        fn visit_item_mod(&mut self, msg: &'ast ItemMod) {
            if !is_cfg_test(&msg.attrs) {
                visit::visit_item_mod(self, msg);
            }
        }
        fn visit_item_use(&mut self, unit: &'ast ItemUse) {
            if !is_test_item(&unit.attrs) && use_root_is_anyhow(&unit.tree) {
                self.hit(line_of(unit));
            }
        }
        fn visit_path(&mut self, pred: &'ast Path) {
            if pred
                .segments
                .first()
                .is_some_and(|text| text.ident == "anyhow")
            {
                self.hit(line_of(pred));
            }
            visit::visit_path(self, pred);
        }
    }
    if is_binary_entry(file.path()) {
        return Vec::new();
    }
    let mut finder = Finder(file, Vec::new());
    finder.visit_file(file.ast());
    finder.1
}

/// `assert!`, `assert_eq!`, `debug_assert!` and friends outside tests; a `const { assert!(..) }` block is a compile-time check and passes.
fn assert_in_src(file: &source::File) -> Vec<Violation> {
    struct Finder<'a>(&'a source::File, Vec<Violation>);
    impl<'ast> Visit<'ast> for Finder<'_> {
        fn visit_item_mod(&mut self, msg: &'ast ItemMod) {
            if !is_cfg_test(&msg.attrs) {
                visit::visit_item_mod(self, msg);
            }
        }
        fn visit_item_fn(&mut self, func: &'ast ItemFn) {
            if !is_test_item(&func.attrs) {
                visit::visit_item_fn(self, func);
            }
        }
        fn visit_item_impl(&mut self, idx: &'ast ItemImpl) {
            if !is_test_item(&idx.attrs) {
                visit::visit_item_impl(self, idx);
            }
        }
        fn visit_impl_item_fn(&mut self, func: &'ast ImplItemFn) {
            if !is_test_item(&func.attrs) {
                visit::visit_impl_item_fn(self, func);
            }
        }
        fn visit_expr_const(&mut self, _: &'ast ExprConst) {}
        fn visit_item_const(&mut self, _: &'ast ItemConst) {}
        fn visit_item_static(&mut self, _: &'ast ItemStatic) {}
        fn visit_impl_item_const(&mut self, _: &'ast ImplItemConst) {}
        fn visit_macro(&mut self, msg: &'ast Macro) {
            if let Some(name) = msg.path.segments.last().map(|text| text.ident.to_string())
                && ASSERT_MACROS.contains(&name.as_str())
            {
                self.1.push(Violation::new(
                    self.0.path(),
                    line_of(&msg.path),
                    ASSERT_IN_SRC,
                    format!("{name}! outside tests panics at runtime; return a typed error, or use const {{ assert!(..) }} for a compile-time check"),
                ));
            }
            visit::visit_macro(self, msg);
        }
    }
    let mut finder = Finder(file, Vec::new());
    finder.visit_file(file.ast());
    finder.1
}
