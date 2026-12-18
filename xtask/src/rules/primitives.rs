//! `bare-primitive`: a core crate's public signature names a quantity or a name by its raw type.

use syn::visit::{self, Visit};
use syn::{
    FnArg, GenericArgument, ImplItem, ItemFn, ItemImpl, ItemMod, ItemTrait, PathArguments,
    ReturnType, Signature, TraitItem, Type,
};

use crate::Violation;
use crate::source::{self, is_cfg_test, is_pub, line_of};

/// Rule id.
pub const RULE: &str = "bare-primitive";

const BARE: [&str; 17] = [
    "u8", "u16", "u32", "u64", "u128", "usize", "i8", "i16", "i32", "i64", "i128", "isize", "f32",
    "f64", "String", "PathBuf", "Duration",
];

/// Public functions, methods and trait methods that take or return a bare primitive.
/// Trait impls are skipped: their signatures are dictated by the trait.
#[must_use]
pub fn check(file: &source::File) -> Vec<Violation> {
    let mut finder = Finder {
        file,
        out: Vec::new(),
    };
    finder.visit_file(file.ast());
    finder.out
}

struct Finder<'a> {
    file: &'a source::File,
    out: Vec<Violation>,
}

impl Finder<'_> {
    fn signature(&mut self, sig: &Signature, item_line: usize) {
        if self.file.allowed(RULE, item_line) {
            return;
        }
        let mut found: Vec<String> = Vec::new();
        for arg in &sig.inputs {
            if let FnArg::Typed(typed) = arg {
                bare(&typed.ty, &mut found);
            }
        }
        if let ReturnType::Type(_, ty) = &sig.output {
            bare(ty, &mut found);
        }
        if !found.is_empty() {
            self.out.push(Violation::new(
                self.file.path(),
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

fn bare_args(arguments: &PathArguments, found: &mut Vec<String>) {
    let PathArguments::AngleBracketed(args) = arguments else {
        return;
    };
    for arg in &args.args {
        if let GenericArgument::Type(inner) = arg {
            bare(inner, found);
        }
    }
}

fn bare(ty: &Type, found: &mut Vec<String>) {
    match ty {
        Type::Path(path) => {
            if let Some(seg) = path.path.segments.last() {
                let name = seg.ident.to_string();
                if BARE.contains(&name.as_str()) {
                    found.push(name);
                }
                bare_args(&seg.arguments, found);
            }
        }
        Type::Reference(reference) => {
            let elem = &*reference.elem;
            if matches!(elem, Type::Path(path) if path.path.is_ident("str")) {
                found.push("&str".to_owned());
            } else if matches!(elem, Type::Path(path) if path.path.is_ident("Path")) {
                found.push("&Path".to_owned());
            } else {
                bare(elem, found);
            }
        }
        Type::Slice(slice) => bare(&slice.elem, found),
        Type::Array(array) => bare(&array.elem, found),
        Type::Paren(path) => bare(&path.elem, found),
        Type::Group(group) => bare(&group.elem, found),
        Type::Tuple(tuple) => tuple.elems.iter().for_each(|elem| bare(elem, found)),
        Type::BareFn(_)
        | Type::ImplTrait(_)
        | Type::Infer(_)
        | Type::Macro(_)
        | Type::Never(_)
        | Type::Ptr(_)
        | Type::TraitObject(_)
        | Type::Verbatim(_)
        | _ => {}
    }
}

impl<'ast> Visit<'ast> for Finder<'_> {
    fn visit_item_mod(&mut self, module: &'ast ItemMod) {
        if !is_cfg_test(&module.attrs) {
            visit::visit_item_mod(self, module);
        }
    }

    fn visit_item_fn(&mut self, func: &'ast ItemFn) {
        if is_pub(&func.vis) {
            self.signature(&func.sig, line_of(func));
        }
    }

    fn visit_item_impl(&mut self, i: &'ast ItemImpl) {
        if i.trait_.is_some() {
            return;
        }
        for item in &i.items {
            if let ImplItem::Fn(method) = item
                && is_pub(&method.vis)
            {
                self.signature(&method.sig, line_of(method));
            }
        }
    }

    fn visit_item_trait(&mut self, trait_def: &'ast ItemTrait) {
        if !is_pub(&trait_def.vis) {
            return;
        }
        for item in &trait_def.items {
            if let TraitItem::Fn(method) = item {
                self.signature(&method.sig, line_of(method));
            }
        }
    }
}
