//! `bare-primitive`: a core crate's public signature names a quantity or a name by its raw type.

use syn::visit::{self, Visit};
use syn::{
    FnArg, GenericArgument, ImplItem, ItemFn, ItemImpl, ItemMod, ItemTrait, PathArguments,
    ReturnType, Signature, TraitItem, Type,
};

use crate::Violation;
use crate::source::{SourceFile, is_cfg_test, is_pub, line_of};

/// Rule id.
pub const RULE: &str = "bare-primitive";

const BARE: [&str; 17] = [
    "u8", "u16", "u32", "u64", "u128", "usize", "i8", "i16", "i32", "i64", "i128", "isize", "f32",
    "f64", "String", "PathBuf", "Duration",
];

/// Public functions, methods and trait methods that take or return a bare primitive.
/// Trait impls are skipped: their signatures are dictated by the trait.
pub fn check(file: &SourceFile) -> Vec<Violation> {
    let mut finder = Finder {
        file,
        out: Vec::new(),
    };
    finder.visit_file(&file.ast);
    finder.out
}

struct Finder<'a> {
    file: &'a SourceFile,
    out: Vec<Violation>,
}

impl Finder<'_> {
    fn signature(&mut self, sig: &Signature, item_line: usize) {
        if self.file.allowed(RULE, item_line) {
            return;
        }
        let mut found: Vec<String> = Vec::new();
        for arg in &sig.inputs {
            if let FnArg::Typed(t) = arg {
                bare(&t.ty, &mut found);
            }
        }
        if let ReturnType::Type(_, ty) = &sig.output {
            bare(ty, &mut found);
        }
        if !found.is_empty() {
            self.out.push(Violation::new(
                &self.file.path,
                line_of(&sig.ident),
                RULE,
                format!(
                    "{}: bare {} in a public signature; use a newtype from ob-units or ob-ids",
                    sig.ident,
                    found.join(", ")
                ),
            ));
        }
    }
}

fn bare(ty: &Type, found: &mut Vec<String>) {
    match ty {
        Type::Path(p) => {
            if let Some(seg) = p.path.segments.last() {
                let name = seg.ident.to_string();
                if BARE.contains(&name.as_str()) {
                    found.push(name);
                }
                if let PathArguments::AngleBracketed(args) = &seg.arguments {
                    for arg in &args.args {
                        if let GenericArgument::Type(inner) = arg {
                            bare(inner, found);
                        }
                    }
                }
            }
        }
        Type::Reference(r) => match &*r.elem {
            Type::Path(p) if p.path.is_ident("str") => found.push("&str".to_owned()),
            Type::Path(p) if p.path.is_ident("Path") => found.push("&Path".to_owned()),
            other => bare(other, found),
        },
        Type::Slice(s) => bare(&s.elem, found),
        Type::Array(a) => bare(&a.elem, found),
        Type::Paren(p) => bare(&p.elem, found),
        Type::Group(g) => bare(&g.elem, found),
        Type::Tuple(t) => t.elems.iter().for_each(|e| bare(e, found)),
        _ => {}
    }
}

impl<'ast> Visit<'ast> for Finder<'_> {
    fn visit_item_mod(&mut self, m: &'ast ItemMod) {
        if !is_cfg_test(&m.attrs) {
            visit::visit_item_mod(self, m);
        }
    }

    fn visit_item_fn(&mut self, f: &'ast ItemFn) {
        if is_pub(&f.vis) {
            self.signature(&f.sig, line_of(f));
        }
    }

    fn visit_item_impl(&mut self, i: &'ast ItemImpl) {
        if i.trait_.is_some() {
            return;
        }
        for item in &i.items {
            if let ImplItem::Fn(m) = item
                && is_pub(&m.vis)
            {
                self.signature(&m.sig, line_of(m));
            }
        }
    }

    fn visit_item_trait(&mut self, t: &'ast ItemTrait) {
        if !is_pub(&t.vis) {
            return;
        }
        for item in &t.items {
            if let TraitItem::Fn(m) = item {
                self.signature(&m.sig, line_of(m));
            }
        }
    }
}
