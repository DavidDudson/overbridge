//! `module-cycle`: top-level modules of one crate that import each other in a ring.
//!
//! An edge is a `crate::<module>` path (in code or a `use`) outside `#[cfg(test)]`, drawn from the
//! top-level module of the file it sits in. Self-edges are dropped, which is where `cargo-modules`
//! reports false cycles. `super::` and `self::` paths and paths inside macro bodies are not followed.

use std::collections::{BTreeMap, BTreeSet};

use syn::visit::{self, Visit};
use syn::{ItemFn, ItemImpl, ItemMod, ItemUse, Path as SynPath, UseTree};

use crate::Violation;
use crate::config::Ceilings;
use crate::rules::ratchet::{self, Counted};
use crate::source::{self, is_cfg_test};

/// Rule id: a crate has more modules in import cycles than its ceiling.
pub const CYCLE: &str = "module-cycle";
/// Rule id: a cycle ceiling is higher than the crate's real count.
pub const STALE: &str = "module-cycle-stale";

/// The top-level module a file belongs to; `None` for the crate root and `src/bin`.
#[must_use]
pub fn module_of(src_dir: &str, path: &str) -> Option<String> {
    let rel = path.strip_prefix(src_dir)?.trim_start_matches('/');
    let first = rel.split('/').next()?;
    let name = first.strip_suffix(".rs").unwrap_or(first);
    (!matches!(name, "lib" | "main" | "bin")).then(|| name.to_owned())
}

fn use_targets(tree: &UseTree, out: &mut BTreeSet<String>) {
    fn first(tree: &UseTree, out: &mut BTreeSet<String>) {
        match tree {
            UseTree::Path(path) => {
                out.insert(path.ident.to_string());
            }
            UseTree::Name(name) => {
                out.insert(name.ident.to_string());
            }
            UseTree::Rename(rename) => {
                out.insert(rename.ident.to_string());
            }
            UseTree::Group(group) => group.items.iter().for_each(|sub| first(sub, out)),
            UseTree::Glob(_) => {}
        }
    }
    match tree {
        UseTree::Path(path) if path.ident == "crate" => first(&path.tree, out),
        UseTree::Group(group) => group.items.iter().for_each(|sub| use_targets(sub, out)),
        UseTree::Path(_) | UseTree::Name(_) | UseTree::Rename(_) | UseTree::Glob(_) => {}
    }
}

fn crate_targets(file: &source::File) -> BTreeSet<String> {
    struct Finder(BTreeSet<String>);
    impl<'ast> Visit<'ast> for Finder {
        fn visit_item_mod(&mut self, module: &'ast ItemMod) {
            if !is_cfg_test(&module.attrs) {
                visit::visit_item_mod(self, module);
            }
        }
        fn visit_item_use(&mut self, item_use: &'ast ItemUse) {
            if !is_cfg_test(&item_use.attrs) {
                use_targets(&item_use.tree, &mut self.0);
            }
        }
        fn visit_item_fn(&mut self, func: &'ast ItemFn) {
            if !is_cfg_test(&func.attrs) {
                visit::visit_item_fn(self, func);
            }
        }
        fn visit_item_impl(&mut self, i: &'ast ItemImpl) {
            if !is_cfg_test(&i.attrs) {
                visit::visit_item_impl(self, i);
            }
        }
        fn visit_path(&mut self, path: &'ast SynPath) {
            let mut segments = path.segments.iter();
            if segments
                .next()
                .is_some_and(|segment| segment.ident == "crate")
                && let Some(next) = segments.next()
            {
                self.0.insert(next.ident.to_string());
            }
            visit::visit_path(self, path);
        }
    }
    let mut finder = Finder(BTreeSet::new());
    finder.visit_file(file.ast());
    finder.0
}

/// The import graph between the top-level modules of one crate.
#[must_use]
pub fn graph(src_dir: &str, files: &[source::File]) -> BTreeMap<String, BTreeSet<String>> {
    let mut edges: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for file in files {
        if let Some(module) = module_of(src_dir, file.path()) {
            edges.entry(module).or_default().extend(crate_targets(file));
        }
    }
    let modules: BTreeSet<String> = edges.keys().cloned().collect();
    for (module, targets) in &mut edges {
        targets.retain(|target| target != module && modules.contains(target));
    }
    edges
}

struct Tarjan<'a> {
    edges: &'a BTreeMap<String, BTreeSet<String>>,
    next: usize,
    index: BTreeMap<&'a str, usize>,
    low: BTreeMap<&'a str, usize>,
    stack: Vec<&'a str>,
    groups: Vec<Vec<String>>,
}

impl<'a> Tarjan<'a> {
    fn visit(&mut self, node: &'a str) {
        self.index.insert(node, self.next);
        self.low.insert(node, self.next);
        self.next = self.next.saturating_add(1);
        self.stack.push(node);
        for target in self.edges.get(node).into_iter().flatten() {
            if !self.index.contains_key(target.as_str()) {
                self.visit(target);
                let low = self.low.get(target.as_str()).copied().unwrap_or(usize::MAX);
                self.lower(node, low);
            } else if self.stack.contains(&target.as_str()) {
                let idx = self
                    .index
                    .get(target.as_str())
                    .copied()
                    .unwrap_or(usize::MAX);
                self.lower(node, idx);
            }
        }
        if self.low.get(node) == self.index.get(node) {
            let mut group = Vec::new();
            let mut done = false;
            while !done && let Some(top) = self.stack.pop() {
                group.push(top.to_owned());
                done = top == node;
            }
            if group.len() > 1 {
                group.sort();
                self.groups.push(group);
            }
        }
    }

    fn lower(&mut self, node: &'a str, to: usize) {
        if let Some(low) = self.low.get_mut(node) {
            *low = (*low).min(to);
        }
    }
}

/// The groups of two or more modules that reach each other, each sorted, the list sorted.
#[must_use]
pub fn cycles(edges: &BTreeMap<String, BTreeSet<String>>) -> Vec<Vec<String>> {
    let mut tarjan = Tarjan {
        edges,
        next: 0,
        index: BTreeMap::new(),
        low: BTreeMap::new(),
        stack: Vec::new(),
        groups: Vec::new(),
    };
    for node in edges.keys() {
        if !tarjan.index.contains_key(node.as_str()) {
            tarjan.visit(node);
        }
    }
    let mut groups = tarjan.groups;
    groups.sort();
    groups
}

/// One crate's cycle count for [`check`]: the modules in cycles, with the groups spelled out.
pub fn counted<'a>(krate: &'a str, manifest: &'a str, groups: &[Vec<String>]) -> Counted<'a> {
    let detail = groups
        .iter()
        .map(|group| group.join(" <-> "))
        .map(|group| format!(" [{group}]"))
        .fold(String::new(), |acc, group| acc + &group);
    Counted {
        krate,
        manifest,
        actual: groups.iter().map(Vec::len).sum(),
        detail: if detail.is_empty() {
            detail
        } else {
            format!("; cycles:{detail}")
        },
    }
}

/// Compares every crate's modules-in-cycles count with `[module-cycles]`.
#[must_use]
pub fn check(counted: &[Counted<'_>], limits: &Ceilings) -> Vec<Violation> {
    ratchet::check(
        (CYCLE, STALE),
        "modules in import cycles",
        "module-cycles",
        counted,
        limits,
    )
}
