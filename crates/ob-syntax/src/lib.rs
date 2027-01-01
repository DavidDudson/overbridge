//! A language as data: its provider registers the grammar and what its syntax nodes mean, and the engine never names
//! it. Not for the hook: it links tree-sitter.

pub use tree_sitter::Language as Grammar;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    Function,
    Method,
    Struct,
    Enum,
    Trait,
    Impl,
    Class,
    Interface,
    TypeAlias,
}

/// How a node of a kind reads as items.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shape {
    /// One item, named by its `name` field.
    Item(Kind),
    /// An [`Shape::Item`] whose members may be items too.
    Container(Kind),
    /// A function, which is a method inside an implementation or trait.
    Function,
    /// The implementation of a type, named by its `type` and `trait` fields.
    Implementation,
    /// A statement of declarators, each an item when it binds a closure.
    Declarations,
    /// A field that is an item when it binds a closure.
    BoundMethod,
}

/// A container that is not itself an item.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Module {
    /// Its `name` and `body` fields.
    Named,
    /// This name, and its `body` field.
    Block(&'static str),
    /// This name, and the node is its own body.
    Itself(&'static str),
}

/// The node kinds of one grammar that the item list reads.
#[derive(Debug, Clone, Copy)]
pub struct ItemRules {
    /// Between a container and the item's name.
    pub joint: &'static str,
    pub shapes: &'static [(&'static str, Shape)],
    pub modules: &'static [(&'static str, Module)],
    /// Nodes that stand for their last child, such as an export.
    pub wrappers: &'static [&'static str],
    /// (wrapper, field): a member wrapped so is the node in that field.
    pub exports: &'static [(&'static str, &'static str)],
    /// Siblings before an item that are part of it, such as attributes.
    pub prefixes: &'static [&'static str],
    pub comments: &'static [&'static str],
    /// Read as one token: their inner gaps are part of the value.
    pub literals: &'static [&'static str],
    /// Values that make a binding a function.
    pub closures: &'static [&'static str],
    /// Keywords that are part of a member's name.
    pub accessors: &'static [&'static str],
    /// Bodies where a `;` only separates members.
    pub member_bodies: &'static [&'static str],
    /// Nodes where a trailing comma tells one element from none.
    pub tuples: &'static [&'static str],
}

#[derive(Debug, Clone, Copy)]
pub struct Language {
    pub extensions: &'static [&'static str],
    pub grammar: fn() -> Grammar,
    pub items: &'static ItemRules,
}

/// How a file's text is coloured.
#[derive(Debug, Clone, Copy)]
pub struct Highlight {
    /// Unique among the registered: a built configuration is kept by it, and an injection names it.
    pub name: &'static str,
    pub extensions: &'static [&'static str],
    pub grammar: fn() -> Grammar,
    /// Read in order: a later pattern of a node wins.
    pub queries: &'static [&'static str],
    pub injections: &'static str,
    /// What the injections parse as.
    pub injected: Option<&'static Self>,
}

/// The highlights a binary registers, one list per provider.
#[derive(Debug, Clone, Copy)]
pub struct Highlights(&'static [&'static [Highlight]]);

impl Highlights {
    pub const NONE: Self = Self(&[]);

    #[must_use]
    pub const fn new(providers: &'static [&'static [Highlight]]) -> Self {
        Self(providers)
    }

    /// By the extension; `None` draws plain.
    #[must_use]
    pub fn for_path(self, path: &str) -> Option<&'static Highlight> {
        let (_, extension) = path.rsplit_once('.')?;

        self.0
            .iter()
            .copied()
            .flatten()
            .find(|highlight| highlight.extensions.contains(&extension))
    }
}

/// The languages a binary registers.
#[derive(Debug, Clone, Copy)]
pub struct Languages(&'static [Language]);

impl Languages {
    #[must_use]
    pub const fn new(languages: &'static [Language]) -> Self {
        Self(languages)
    }

    /// By the extension.
    #[must_use]
    pub fn for_path(self, path: &str) -> Option<&'static Language> {
        let (_, extension) = path.rsplit_once('.')?;

        self.0
            .iter()
            .find(|language| language.extensions.contains(&extension))
    }
}
