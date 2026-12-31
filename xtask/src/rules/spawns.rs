use std::path::{Path, PathBuf};

use syn::visit::{self, Visit};
use syn::{Expr, ExprCall, ExprLit, ImplItemFn, Item, ItemFn, ItemMod, Lit};

use crate::Violation;
use crate::source::{self, is_cfg_test, line_of};

/// A `git` `Command` built outside `ob-gitrun`, which alone bounds and meters it.
pub const GIT_SPAWN: &str = "git-spawn";

/// Runs over one crate's files; test code, inline or in a `#[cfg(test)]` module file, is exempt.
#[must_use]
pub fn check(files: &[source::File]) -> Vec<Violation> {
    let tests: Vec<PathBuf> = files.iter().flat_map(test_modules).collect();

    files
        .iter()
        .filter(|file| {
            let path = Path::new(file.path());

            !is_cfg_test(&file.ast().attrs) && !tests.iter().any(|test| path.starts_with(test))
        })
        .flat_map(|file| {
            let mut finder = Finder {
                file,
                out: Vec::new(),
            };
            finder.visit_file(file.ast());
            finder.out
        })
        .collect()
}

/// The file and the folder of each `#[cfg(test)] mod name;` in `file`.
fn test_modules(file: &source::File) -> impl Iterator<Item = PathBuf> {
    let path = Path::new(file.path());
    let parent = path.parent().unwrap_or_else(|| Path::new(""));
    let dir = match path.file_stem().and_then(|stem| stem.to_str()) {
        Some("lib" | "main" | "mod") | None => parent.to_path_buf(),
        Some(stem) => parent.join(stem),
    };

    file.ast()
        .items
        .iter()
        .filter_map(|item| {
            let Item::Mod(module) = item else {
                return None;
            };

            (module.content.is_none() && is_cfg_test(&module.attrs))
                .then(|| module.ident.to_string())
        })
        .flat_map(move |name| [dir.join(format!("{name}.rs")), dir.join(name)])
}

struct Finder<'a> {
    file: &'a source::File,
    out: Vec<Violation>,
}

impl<'ast> Visit<'ast> for Finder<'_> {
    fn visit_item_mod(&mut self, module: &'ast ItemMod) {
        if !is_cfg_test(&module.attrs) {
            visit::visit_item_mod(self, module);
        }
    }

    fn visit_item_fn(&mut self, func: &'ast ItemFn) {
        if !is_cfg_test(&func.attrs) {
            visit::visit_item_fn(self, func);
        }
    }

    fn visit_impl_item_fn(&mut self, func: &'ast ImplItemFn) {
        if !is_cfg_test(&func.attrs) {
            visit::visit_impl_item_fn(self, func);
        }
    }

    fn visit_expr_call(&mut self, call: &'ast ExprCall) {
        let line = line_of(call);

        if spawns_git(call) && !self.file.allowed(GIT_SPAWN, line) {
            self.out.push(Violation::new(
                self.file.path(),
                line,
                GIT_SPAWN,
                "`git` spawned directly; use `ob_git::run_git` or `GitCall`, which limit and count it"
                    .to_owned(),
            ));
        }
        visit::visit_expr_call(self, call);
    }
}

fn spawns_git(call: &ExprCall) -> bool {
    let Expr::Path(func) = call.func.as_ref() else {
        return false;
    };
    let mut last = func
        .path
        .segments
        .iter()
        .rev()
        .map(|segment| &segment.ident);
    let is_new = last.next().is_some_and(|ident| ident == "new");
    let of_command = last.next().is_some_and(|ident| ident == "Command");
    let git = matches!(
        call.args.first(),
        Some(Expr::Lit(ExprLit { lit: Lit::Str(program), .. })) if program.value() == "git"
    );

    is_new && of_command && git
}
