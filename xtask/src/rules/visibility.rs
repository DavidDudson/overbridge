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
        Item::Fn(i) => &i.attrs,
        Item::Struct(i) => &i.attrs,
        Item::Enum(i) => &i.attrs,
        Item::Union(i) => &i.attrs,
        Item::Trait(i) => &i.attrs,
        Item::Type(i) => &i.attrs,
        Item::Const(i) => &i.attrs,
        Item::Static(i) => &i.attrs,
        _ => &[],
    }
}

fn walk(items: &[Item], out: &mut Surface) {
    for item in items.iter().filter(|i| !is_cfg_test(attrs(i))) {
        match item {
            Item::Mod(m) if !is_cfg_test(&m.attrs) => {
                out.modules += usize::from(is_pub(&m.vis));
                if let Some((_, inner)) = &m.content {
                    walk(inner, out);
                }
            }
            Item::Fn(i) if is_pub(&i.vis) => out.items.push(i.sig.ident.to_string()),
            Item::Struct(i) if is_pub(&i.vis) => out.items.push(i.ident.to_string()),
            Item::Enum(i) if is_pub(&i.vis) => out.items.push(i.ident.to_string()),
            Item::Union(i) if is_pub(&i.vis) => out.items.push(i.ident.to_string()),
            Item::Trait(i) if is_pub(&i.vis) => out.items.push(i.ident.to_string()),
            Item::Type(i) if is_pub(&i.vis) => out.items.push(i.ident.to_string()),
            Item::Const(i) if is_pub(&i.vis) => out.items.push(i.ident.to_string()),
            Item::Static(i) if is_pub(&i.vis) => out.items.push(i.ident.to_string()),
            Item::Impl(i) if i.trait_.is_none() && !is_cfg_test(&i.attrs) => {
                for member in &i.items {
                    match member {
                        ImplItem::Fn(m) if is_pub(&m.vis) => {
                            out.items.push(m.sig.ident.to_string());
                        }
                        ImplItem::Const(m) if is_pub(&m.vis) => out.items.push(m.ident.to_string()),
                        ImplItem::Type(m) if is_pub(&m.vis) => out.items.push(m.ident.to_string()),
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
    walk(&file.ast.items, &mut out);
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
                proc_macro2::TokenTree::Ident(i) => {
                    out.insert(i.to_string());
                }
                proc_macro2::TokenTree::Group(g) => collect(g.stream(), out),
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
    names.iter().filter(|n| !elsewhere.contains(*n)).count()
}
