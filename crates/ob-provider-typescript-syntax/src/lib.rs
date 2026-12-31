//! The grammars of TypeScript and TSX files and what their nodes mean.

use ob_syntax::{ItemRules, Kind, Language, Module, Shape};

const ITEMS: ItemRules = ItemRules {
    joint: ".",
    shapes: &[
        ("function_declaration", Shape::Item(Kind::Function)),
        (
            "generator_function_declaration",
            Shape::Item(Kind::Function),
        ),
        ("function_signature", Shape::Item(Kind::Function)),
        ("method_definition", Shape::Item(Kind::Method)),
        ("method_signature", Shape::Item(Kind::Method)),
        ("abstract_method_signature", Shape::Item(Kind::Method)),
        ("enum_declaration", Shape::Item(Kind::Enum)),
        ("class_declaration", Shape::Container(Kind::Class)),
        ("abstract_class_declaration", Shape::Container(Kind::Class)),
        ("interface_declaration", Shape::Item(Kind::Interface)),
        ("type_alias_declaration", Shape::Item(Kind::TypeAlias)),
        ("lexical_declaration", Shape::Declarations),
        ("variable_declaration", Shape::Declarations),
        ("public_field_definition", Shape::BoundMethod),
    ],
    modules: &[
        ("statement_block", Module::Itself("global")),
        ("internal_module", Module::Named),
        ("module", Module::Named),
    ],
    wrappers: &[
        "export_statement",
        "ambient_declaration",
        "expression_statement",
    ],
    exports: &[("export_statement", "declaration")],
    prefixes: &["decorator"],
    comments: &["comment"],
    literals: &["string", "template_string", "regex"],
    closures: &[
        "arrow_function",
        "function_expression",
        "generator_function",
    ],
    accessors: &["get", "set"],
    member_bodies: &["class_body"],
    tuples: &["tuple_type", "tuple_pattern", "tuple_expression"],
};

pub const TYPESCRIPT: Language = Language {
    extensions: &["ts", "mts", "cts"],
    grammar: || tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
    items: &ITEMS,
};

pub const TSX: Language = Language {
    extensions: &["tsx"],
    grammar: || tree_sitter_typescript::LANGUAGE_TSX.into(),
    items: &ITEMS,
};
