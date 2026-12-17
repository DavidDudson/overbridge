//! `pub-budget` and `pub-mod`: how much of a crate is public, as a ceiling that only goes down.
//!
//! Counted with `syn`, not rustdoc JSON: no nightly flag and no second build, at the price of being an
//! upper bound (a `pub` item in a private module still counts). `pub(crate)` and narrower do not count.

use std::collections::BTreeSet;

use syn::{ImplItem, Item};

use crate::Violation;
use crate::config::Ceilings;
use crate::rules::ratchet::{self, Counted};
use crate::source::{SourceFile, is_cfg_test, is_pub};

/// Rule id: more `pub` items than the ceiling.
pub const PUB: &str = "pub-budget";
/// Rule id: the `pub` ceiling is higher than the real count.
pub const PUB_STALE: &str = "pub-budget-stale";
/// Rule id: more `pub mod` than the ceiling.
pub const MOD: &str = "pub-mod";
/// Rule id: the `pub mod` ceiling is higher than the real count.
pub const MOD_STALE: &str = "pub-mod-stale";

/// What one file makes public.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Surface {
    /// Names of `pub` items other than modules: fn, struct, enum, union, trait, type, const, static and
    /// `pub` members of inherent impls.
    pub items: Vec<String>,
    /// How many `pub mod` declarations.
    pub modules: usize,
}

fn attrs(item: &Item) -> &[syn::Attribute] {
    match item {
        Item::Fn(inner) => &inner.attrs,
        Item::Struct(inner) => &inner.attrs,
        Item::Enum(inner) => &inner.attrs,
        Item::Union(inner) => &inner.attrs,
        Item::Trait(inner) => &inner.attrs,
        Item::Type(inner) => &inner.attrs,
        Item::Const(inner) => &inner.attrs,
        Item::Static(inner) => &inner.attrs,
        _ => &[],
    }
}

fn walk(items: &[Item], out: &mut Surface) {
    for item in items
        .iter()
        .filter(|candidate| !is_cfg_test(attrs(candidate)))
    {
        match item {
            Item::Mod(module) if !is_cfg_test(&module.attrs) => {
                out.modules += usize::from(is_pub(&module.vis));
                if let Some((_, inner)) = &module.content {
                    walk(inner, out);
                }
            }
            Item::Fn(candidate) if is_pub(&candidate.vis) => {
                out.items.push(candidate.sig.ident.to_string());
            }
            Item::Struct(candidate) if is_pub(&candidate.vis) => {
                out.items.push(candidate.ident.to_string());
            }
            Item::Enum(candidate) if is_pub(&candidate.vis) => {
                out.items.push(candidate.ident.to_string());
            }
            Item::Union(candidate) if is_pub(&candidate.vis) => {
                out.items.push(candidate.ident.to_string());
            }
            Item::Trait(candidate) if is_pub(&candidate.vis) => {
                out.items.push(candidate.ident.to_string());
            }
            Item::Type(candidate) if is_pub(&candidate.vis) => {
                out.items.push(candidate.ident.to_string());
            }
            Item::Const(candidate) if is_pub(&candidate.vis) => {
                out.items.push(candidate.ident.to_string());
            }
            Item::Static(candidate) if is_pub(&candidate.vis) => {
                out.items.push(candidate.ident.to_string());
            }
            Item::Impl(candidate)
                if candidate.trait_.is_none() && !is_cfg_test(&candidate.attrs) =>
            {
                for member in &candidate.items {
                    match member {
                        ImplItem::Fn(module) if is_pub(&module.vis) => {
                            out.items.push(module.sig.ident.to_string());
                        }
                        ImplItem::Const(module) if is_pub(&module.vis) => {
                            out.items.push(module.ident.to_string());
                        }
                        ImplItem::Type(module) if is_pub(&module.vis) => {
                            out.items.push(module.ident.to_string());
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
}

/// The public surface of one file.
pub fn surface(file: &SourceFile) -> Surface {
    let mut out = Surface::default();
    walk(&file.ast().items, &mut out);
    out
}

/// Compares every crate's `pub` item count with `[pub-budget]`.
pub fn check_items(counted: &[Counted<'_>], limits: &Ceilings) -> Vec<Violation> {
    ratchet::check((PUB, PUB_STALE), "pub items", "pub-budget", counted, limits)
}

/// Compares every crate's `pub mod` count with `[pub-mod]`.
pub fn check_mods(counted: &[Counted<'_>], limits: &Ceilings) -> Vec<Violation> {
    ratchet::check(
        (MOD, MOD_STALE),
        "pub mod items",
        "pub-mod",
        counted,
        limits,
    )
}

/// Every identifier in a file's tokens, for the "named by another crate" count in `--report`.
pub fn idents(file: &SourceFile) -> BTreeSet<String> {
    fn collect(stream: proc_macro2::TokenStream, out: &mut BTreeSet<String>) {
        for tree in stream {
            match tree {
                proc_macro2::TokenTree::Ident(ident) => {
                    out.insert(ident.to_string());
                }
                proc_macro2::TokenTree::Group(group) => collect(group.stream(), out),
                proc_macro2::TokenTree::Punct(_) | proc_macro2::TokenTree::Literal(_) => {}
            }
        }
    }
    let mut out = BTreeSet::new();
    if let Ok(stream) = file.text().parse::<proc_macro2::TokenStream>() {
        collect(stream, &mut out);
    }
    out
}

/// How many of `names` appear in none of `elsewhere`, the identifiers other crates use. An upper bound
/// on what could go private: a name that merely matches an unrelated identifier counts as used.
pub fn unused_outside(names: &[String], elsewhere: &BTreeSet<String>) -> usize {
    names
        .iter()
        .filter(|name| !elsewhere.contains(*name))
        .count()
}
