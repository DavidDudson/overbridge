//! The grammar of Rust files and what its nodes mean.

use ob_syntax::{Highlight, ItemRules, Kind, Language, Module, Shape};

const ITEMS: ItemRules = ItemRules {
    joint: "::",
    shapes: &[
        ("function_item", Shape::Function),
        ("function_signature_item", Shape::Function),
        ("struct_item", Shape::Item(Kind::Struct)),
        ("union_item", Shape::Item(Kind::Struct)),
        ("enum_item", Shape::Item(Kind::Enum)),
        ("trait_item", Shape::Container(Kind::Trait)),
        ("impl_item", Shape::Implementation),
        ("type_item", Shape::Item(Kind::TypeAlias)),
    ],
    modules: &[
        ("mod_item", Module::Named),
        ("foreign_mod_item", Module::Block("extern")),
    ],
    wrappers: &["expression_statement"],
    exports: &[],
    prefixes: &["attribute_item"],
    comments: &["line_comment", "block_comment"],
    literals: &["string_literal", "raw_string_literal", "char_literal"],
    closures: &[],
    accessors: &[],
    member_bodies: &[],
    tuples: &["tuple_expression", "tuple_type", "tuple_pattern"],
};

pub const RUST: Language = Language {
    extensions: &["rs"],
    grammar: || tree_sitter_rust::LANGUAGE.into(),
    items: &ITEMS,
};

pub const HIGHLIGHTS: &[Highlight] = &[Highlight {
    name: "rust",
    extensions: ob_provider_rust::EXTENSIONS,
    grammar: || tree_sitter_rust::LANGUAGE.into(),
    queries: &[tree_sitter_rust::HIGHLIGHTS_QUERY],
    injections: "",
    injected: None,
}];
