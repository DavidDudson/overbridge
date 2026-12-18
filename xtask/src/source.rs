//! A parsed Rust file plus the helpers every source rule shares.

use proc_macro2::Span;
use syn::spanned::Spanned;
use syn::{Attribute, Type, Visibility};

use crate::Violation;

/// A file read from disk (or a fixture), parsed once.
pub struct File {
    path: String,
    text: String,
    ast: syn::File,
}

impl std::fmt::Debug for File {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("File")
            .field("path", &self.path)
            .finish_non_exhaustive()
    }
}

impl File {
    /// Path as shown in violations.
    pub(crate) fn path(&self) -> &str {
        &self.path
    }

    /// The syntax tree.
    pub(crate) const fn ast(&self) -> &syn::File {
        &self.ast
    }

    /// Parses `text`; a syntax error comes back as a `parse-error` violation.
    ///
    /// # Errors
    /// A `parse-error` [`Violation`] at the line of the syntax error when `text` is not valid Rust.
    pub fn parse(path: &str, text: &str) -> Result<Self, Box<Violation>> {
        match syn::parse_file(text) {
            Ok(ast) => Ok(Self {
                path: path.to_owned(),
                text: text.to_owned(),
                ast,
            }),
            Err(err) => Err(Box::new(Violation::new(
                path,
                line(err.span()),
                "parse-error",
                err.to_string(),
            ))),
        }
    }

    /// True when the line above `item_line` is `// arch-allow(<rule>): <reason>`.
    #[must_use]
    pub fn allowed(&self, rule: &str, item_line: usize) -> bool {
        item_line
            .checked_sub(2)
            .and_then(|above| self.text.lines().nth(above))
            .is_some_and(|line| {
                line.trim_start()
                    .starts_with(&format!("// arch-allow({rule})"))
            })
    }

    /// The file's text.
    #[must_use]
    pub fn text(&self) -> &str {
        &self.text
    }

    /// How many lines the file has.
    #[must_use]
    pub fn line_count(&self) -> usize {
        self.text.lines().count()
    }

    /// How many `// arch-allow(...)` escapes the file holds.
    #[must_use]
    pub fn allow_count(&self) -> usize {
        self.text
            .lines()
            .filter(|line| line.trim_start().starts_with("// arch-allow("))
            .count()
    }
}

/// The 1-based start line of a span.
#[must_use]
pub fn line(span: Span) -> usize {
    span.start().line
}

/// The 1-based start line of any syntax node.
pub fn line_of(node: &impl Spanned) -> usize {
    line(node.span())
}

/// `pub`, not `pub(crate)` or private.
#[must_use]
pub const fn is_pub(vis: &Visibility) -> bool {
    matches!(vis, Visibility::Public(_))
}

/// `#[cfg(test)]`.
#[must_use]
pub fn is_cfg_test(attrs: &[Attribute]) -> bool {
    attrs.iter().any(|attr| {
        attr.path().is_ident("cfg")
            && matches!(attr.parse_args::<syn::Ident>(), Ok(ident) if ident == "test")
    })
}

/// The last path segment of a type, `Foo` for `a::b::Foo<T>`.
#[must_use]
pub fn type_name(ty: &Type) -> Option<String> {
    match ty {
        Type::Path(path) => path
            .path
            .segments
            .last()
            .map(|segment| segment.ident.to_string()),
        Type::Array(_)
        | Type::BareFn(_)
        | Type::Group(_)
        | Type::ImplTrait(_)
        | Type::Infer(_)
        | Type::Macro(_)
        | Type::Never(_)
        | Type::Paren(_)
        | Type::Ptr(_)
        | Type::Reference(_)
        | Type::Slice(_)
        | Type::TraitObject(_)
        | Type::Tuple(_)
        | Type::Verbatim(_)
        | _ => None,
    }
}
