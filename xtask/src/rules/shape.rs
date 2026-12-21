//! Rules about the shape of types and traits: `deref-newtype`, `mut-self`, `dyn-in-core`, `trait-size`.

use std::collections::{BTreeMap, BTreeSet};

use syn::visit::{self, Visit};
use syn::{
    Fields, FnArg, ImplItem, ImplItemFn, ItemImpl, ItemMod, ItemStruct, ItemTrait, ReceiverKind,
    TraitItem, Type, TypeTraitObject,
};

use crate::Violation;
use crate::source::{self, is_cfg_test, line_of, type_name};

/// Rule id: `Deref` or `DerefMut` on a single-field tuple struct.
pub const DEREF_NEWTYPE: &str = "deref-newtype";
/// Rule id: an inherent `&mut self` method in a core crate.
pub const MUT_SELF: &str = "mut-self";
/// Rule id: a `dyn` type in a core crate.
pub const DYN_IN_CORE: &str = "dyn-in-core";
/// Rule id: a trait with too many required methods.
pub const TRAIT_SIZE: &str = "trait-size";

/// Most required methods one trait may have.
pub const MAX_REQUIRED_METHODS: usize = 5;

/// `Deref` on a newtype leaks the whole API of the type it wraps. Checked crate-wide.
#[must_use]
pub fn deref_newtype(files: &[source::File]) -> Vec<Violation> {
    struct Newtypes(BTreeSet<String>);
    impl<'ast> Visit<'ast> for Newtypes {
        fn visit_item_struct(&mut self, item: &'ast ItemStruct) {
            if matches!(&item.fields, Fields::Unnamed(fields) if fields.unnamed.len() == 1) {
                self.0.insert(item.ident.to_string());
            }
        }
    }
    struct Finder<'a>(&'a source::File, &'a BTreeSet<String>, Vec<Violation>);
    impl<'ast> Visit<'ast> for Finder<'_> {
        fn visit_item_impl(&mut self, i: &'ast ItemImpl) {
            let tr = i
                .trait_
                .as_ref()
                .and_then(|(path, _)| path.segments.last())
                .map(|segment| segment.ident.to_string());
            let name = type_name(&i.self_ty);
            if let (Some(tr), Some(name)) = (tr, name)
                && (tr == "Deref" || tr == "DerefMut")
                && self.1.contains(&name)
                && !self.0.allowed(DEREF_NEWTYPE, line_of(i))
            {
                self.2.push(Violation::new(
                    self.0.path(),
                    line_of(i),
                    DEREF_NEWTYPE,
                    format!("{name} is a newtype; replace {tr} with AsRef or a named accessor"),
                ));
            }
        }
    }
    let mut newtypes = Newtypes(BTreeSet::new());
    for file in files {
        newtypes.visit_file(file.ast());
    }
    let mut out = Vec::new();
    for file in files {
        let mut finder = Finder(file, &newtypes.0, Vec::new());
        finder.visit_file(file.ast());
        out.append(&mut finder.2);
    }
    out
}

/// Inherent methods that take `&mut self`: core types are values, so return a new one.
#[must_use]
pub fn mut_self(file: &source::File) -> Vec<Violation> {
    struct Finder<'a>(&'a source::File, Vec<Violation>);
    impl Finder<'_> {
        fn check(&mut self, method: &ImplItemFn) {
            let Some(FnArg::Receiver(receiver)) = method.sig.inputs.first() else {
                return;
            };
            let by_mut_ref = match &receiver.kind {
                ReceiverKind::Reference(.., mutability) => mutability.is_some(),
                ReceiverKind::Typed(_, ty) => {
                    matches!(&**ty, Type::Reference(reference) if reference.mutability.is_some())
                }
                ReceiverKind::Value | _ => false,
            };
            if by_mut_ref && !self.0.allowed(MUT_SELF, line_of(method)) {
                self.1.push(Violation::new(
                    self.0.path(),
                    line_of(&method.sig.ident),
                    MUT_SELF,
                    format!(
                        "{}: `&mut self` on a core type; take self and return a new value",
                        method.sig.ident
                    ),
                ));
            }
        }
    }
    impl<'ast> Visit<'ast> for Finder<'_> {
        fn visit_item_mod(&mut self, module: &'ast ItemMod) {
            if !is_cfg_test(&module.attrs) {
                visit::visit_item_mod(self, module);
            }
        }
        fn visit_item_impl(&mut self, i: &'ast ItemImpl) {
            if i.trait_.is_some() {
                return;
            }
            let methods = i.items.iter().filter_map(|item| match item {
                ImplItem::Fn(method) => Some(method),
                ImplItem::Const(_)
                | ImplItem::Type(_)
                | ImplItem::Macro(_)
                | ImplItem::Verbatim(_)
                | _ => None,
            });
            for method in methods {
                self.check(method);
            }
        }
    }
    let mut finder = Finder(file, Vec::new());
    finder.visit_file(file.ast());
    finder.1
}

/// `dyn` in a core crate: core is generic and statically dispatched.
#[must_use]
pub fn dyn_in_core(file: &source::File) -> Vec<Violation> {
    struct Finder<'a>(&'a source::File, Vec<Violation>);
    impl<'ast> Visit<'ast> for Finder<'_> {
        fn visit_item_mod(&mut self, module: &'ast ItemMod) {
            if !is_cfg_test(&module.attrs) {
                visit::visit_item_mod(self, module);
            }
        }
        fn visit_type_trait_object(&mut self, object: &'ast TypeTraitObject) {
            if object.dyn_token.is_some() && !self.0.allowed(DYN_IN_CORE, line_of(object)) {
                self.1.push(Violation::new(
                    self.0.path(),
                    line_of(object),
                    DYN_IN_CORE,
                    "dyn in a core crate; use a generic parameter",
                ));
            }
            visit::visit_type_trait_object(self, object);
        }
    }
    let mut finder = Finder(file, Vec::new());
    finder.visit_file(file.ast());
    finder.1
}

/// Rule id: a trait ceiling is higher than the trait's real size, or names no trait.
pub const TRAIT_SIZE_STALE: &str = "trait-size-stale";

/// The required-method count of every trait in `files`, keyed `crate::Trait` (the largest wins when two
/// modules reuse a name).
#[must_use]
pub fn trait_sizes(files: &[source::File], krate: &str) -> BTreeMap<String, usize> {
    struct Finder<'a>(&'a str, BTreeMap<String, usize>);
    impl<'ast> Visit<'ast> for Finder<'_> {
        fn visit_item_trait(&mut self, item: &'ast ItemTrait) {
            let required = item
                .items
                .iter()
                .filter(
                    |member| matches!(member, TraitItem::Fn(method) if method.default.is_none()),
                )
                .count();
            let slot = self
                .1
                .entry(format!("{}::{}", self.0, item.ident))
                .or_insert(0);
            *slot = (*slot).max(required);
        }
    }
    let mut finder = Finder(krate, BTreeMap::new());
    for file in files {
        finder.visit_file(file.ast());
    }
    finder.1
}

/// Every `[trait-size]` entry must match a real trait at exactly its size: a ceiling only goes down.
#[must_use]
pub fn trait_ceilings_stale(
    sizes: &BTreeMap<String, usize>,
    limits: &BTreeMap<String, usize>,
) -> Vec<Violation> {
    limits
        .iter()
        .filter_map(|(key, ceiling)| match sizes.get(key) {
            None => Some(format!("[trait-size] names {key}, which is not a trait in the workspace")),
            Some(actual) if actual < ceiling => Some(format!(
                "[trait-size] gives {key} {ceiling} required methods but it has {actual}; lower the ceiling to {actual}{}",
                if *actual <= MAX_REQUIRED_METHODS { " or remove the entry" } else { "" }
            )),
            Some(_) => None,
        })
        .map(|message| Violation::new("arch/arch.toml", 1, TRAIT_SIZE_STALE, message))
        .collect()
}

/// A trait with more than five required methods does more than one job. `limits` holds the ceilings of
/// existing larger traits, keyed `crate::Trait`.
#[must_use]
pub fn trait_size(
    file: &source::File,
    krate: &str,
    limits: &BTreeMap<String, usize>,
) -> Vec<Violation> {
    struct Finder<'a>(
        &'a source::File,
        &'a str,
        &'a BTreeMap<String, usize>,
        Vec<Violation>,
    );
    impl<'ast> Visit<'ast> for Finder<'_> {
        fn visit_item_trait(&mut self, item: &'ast ItemTrait) {
            let required = item
                .items
                .iter()
                .filter(
                    |member| matches!(member, TraitItem::Fn(method) if method.default.is_none()),
                )
                .count();
            let max = self
                .2
                .get(&format!("{}::{}", self.1, item.ident))
                .copied()
                .unwrap_or(MAX_REQUIRED_METHODS);
            if required > max && !self.0.allowed(TRAIT_SIZE, line_of(item)) {
                self.3.push(Violation::new(
                    self.0.path(),
                    line_of(&item.ident),
                    TRAIT_SIZE,
                    format!(
                        "{} has {required} required methods, at most {max}; split it",
                        item.ident
                    ),
                ));
            }
        }
    }
    let mut finder = Finder(file, krate, limits, Vec::new());
    finder.visit_file(file.ast());
    finder.3
}
