//! Languages with no tooling of their own, so no provider descriptor: the files they are and how the diff reads them.

use ob_lang::{Comments, Feature, Language, LineRules, Syntax};

pub const JSON: &[&str] = &["json"];
pub const TOML: &[&str] = &["toml"];
pub const YAML: &[&str] = &["yaml", "yml"];
pub const MARKDOWN: &[&str] = &["md"];
pub const SHELL: &[&str] = &["sh", "bash", "zsh"];
pub const NIX: &[&str] = &["nix"];

/// Every list of extensions a window colours.
pub const COLOURED: &[&[&str]] = &[JSON, TOML, YAML, MARKDOWN, SHELL, NIX];

const PYTHON_LINES: LineRules = LineRules {
    imports: Some(
        r"(?m)^\s*(?:from\s+[A-Za-z0-9_.]+\s+import\s+(?:\([^)]*\)|[^\n(;#]+)|import\s+[^\n;#]+)\s*;?\s*(?:#[^\n]*)?$",
    ),
    opener: Some(r"^from\s+\S+\s+import\s*\($"),
    indent: true,
    quotes: true,
    ..LineRules::HASH
};

const GO_LINES: LineRules = LineRules {
    comment: &["//"],
    imports: Some(r#"(?m)^\s*import\s*(?:\([^)]*\)|(?:[A-Za-z0-9_.]+\s+)?"[^"]+")\s*$"#),
    opener: Some(r"^import\s*\($"),
    ..LineRules::PLAIN
};

const JVM_LINES: LineRules = LineRules {
    comment: LineRules::SLASH,
    imports: Some(
        r"(?m)^\s*(?:(?:import|package)[ \t]+[^\n;(=]+;?|(?:global[ \t]+)?using[ \t]+(?:(?:static[ \t]+)?[A-Za-z_][A-Za-z0-9_.:]*|[A-Za-z_][A-Za-z0-9_]*[ \t]*=[ \t]*[A-Za-z0-9_.:<>,?\[\] \t]+);)\s*$",
    ),
    comments: Comments::Block,
    ..LineRules::PLAIN
};

const C_LINES: LineRules = LineRules {
    comment: LineRules::SLASH,
    imports: Some(r#"(?m)^\s*#\s*(?:include|import)\s+[<"][^>"]+[>"]\s*$"#),
    comments: Comments::Block,
    ..LineRules::PLAIN
};

const HASH_INDENT_LINES: LineRules = LineRules {
    indent: true,
    ..LineRules::HASH
};

const JVM_SYNTAX: Syntax = Syntax {
    keywords: &[
        "abstract",
        "break",
        "case",
        "catch",
        "class",
        "const",
        "continue",
        "data",
        "default",
        "do",
        "else",
        "enum",
        "extends",
        "false",
        "final",
        "finally",
        "for",
        "fun",
        "if",
        "implements",
        "import",
        "in",
        "interface",
        "internal",
        "is",
        "let",
        "new",
        "null",
        "object",
        "open",
        "override",
        "package",
        "private",
        "protected",
        "public",
        "readonly",
        "return",
        "sealed",
        "static",
        "super",
        "suspend",
        "switch",
        "this",
        "throw",
        "throws",
        "true",
        "try",
        "val",
        "var",
        "void",
        "when",
        "while",
        "yield",
    ],
    long: &["\"\"\""],
    ..Syntax::C_LIKE
};

const CPP_SYNTAX: Syntax = Syntax {
    keywords: &[
        "auto",
        "bool",
        "break",
        "case",
        "char",
        "class",
        "const",
        "continue",
        "default",
        "delete",
        "do",
        "double",
        "else",
        "enum",
        "extern",
        "false",
        "float",
        "for",
        "goto",
        "if",
        "inline",
        "int",
        "long",
        "namespace",
        "new",
        "nullptr",
        "private",
        "protected",
        "public",
        "return",
        "short",
        "signed",
        "sizeof",
        "static",
        "struct",
        "switch",
        "template",
        "this",
        "throw",
        "true",
        "typedef",
        "union",
        "unsigned",
        "virtual",
        "void",
        "volatile",
        "while",
    ],
    ..Syntax::C_LIKE
};

const GO_SYNTAX: Syntax = Syntax {
    keywords: &[
        "break",
        "case",
        "chan",
        "const",
        "continue",
        "default",
        "defer",
        "else",
        "fallthrough",
        "false",
        "for",
        "func",
        "go",
        "goto",
        "if",
        "import",
        "interface",
        "map",
        "nil",
        "package",
        "range",
        "return",
        "select",
        "struct",
        "switch",
        "true",
        "type",
        "var",
    ],
    long: &["`"],
    ..Syntax::C_LIKE
};

const PYTHON_SYNTAX: Syntax = Syntax {
    keywords: &[
        "False", "None", "True", "and", "as", "assert", "async", "await", "break", "class",
        "continue", "def", "del", "elif", "else", "except", "finally", "for", "from", "global",
        "if", "import", "in", "is", "lambda", "nonlocal", "not", "or", "pass", "raise", "return",
        "self", "try", "while", "with", "yield",
    ],
    long: &["\"\"\"", "'''"],
    features: &[Feature::Indent],
    ..Syntax::HASH
};

const SHELL_SYNTAX: Syntax = Syntax {
    keywords: &[
        "case", "do", "done", "elif", "else", "esac", "false", "fi", "for", "function", "if", "in",
        "return", "then", "true", "until", "while",
    ],
    features: &[
        Feature::SpacedComment,
        Feature::MultilineStrings,
        Feature::Heredocs,
    ],
    ..Syntax::HASH
};

const RUBY_SYNTAX: Syntax = Syntax {
    keywords: &[
        "begin", "class", "def", "do", "else", "elsif", "end", "ensure", "false", "for", "if",
        "module", "nil", "rescue", "return", "self", "super", "then", "true", "unless", "until",
        "when", "while", "yield",
    ],
    features: &[
        Feature::SpacedComment,
        Feature::MultilineStrings,
        Feature::Heredocs,
    ],
    ..Syntax::HASH
};

const NIX_SYNTAX: Syntax = Syntax {
    keywords: &[
        "assert", "else", "false", "if", "in", "inherit", "let", "null", "rec", "then", "true",
        "with",
    ],
    quotes: "\"",
    long: &["''"],
    features: &[
        Feature::SpacedComment,
        Feature::BlockComments,
        Feature::MultilineStrings,
    ],
    ..Syntax::HASH
};

const TOML_SYNTAX: Syntax = Syntax {
    long: &["\"\"\"", "'''"],
    ..Syntax::HASH
};

const YAML_SYNTAX: Syntax = Syntax {
    features: &[
        Feature::SpacedComment,
        Feature::BareQuotes,
        Feature::Indent,
        Feature::BlockScalars,
    ],
    ..Syntax::HASH
};

const CSS_SYNTAX: Syntax = Syntax {
    quotes: "\"'",
    features: &[Feature::BlockComments],
    ..Syntax::PLAIN
};

/// How the diff reads these files.
pub const DIFF: &[Language] = &[
    Language {
        extensions: &["py"],
        lines: &PYTHON_LINES,
        syntax: PYTHON_SYNTAX,
    },
    Language {
        extensions: &["go"],
        lines: &GO_LINES,
        syntax: GO_SYNTAX,
    },
    Language {
        extensions: &["java", "kt", "kts", "scala", "swift", "dart", "cs"],
        lines: &JVM_LINES,
        syntax: JVM_SYNTAX,
    },
    Language {
        extensions: &["c", "h", "cc", "cpp", "hpp"],
        lines: &C_LINES,
        syntax: CPP_SYNTAX,
    },
    Language {
        extensions: &["sh", "bash"],
        lines: &LineRules::HASH,
        syntax: SHELL_SYNTAX,
    },
    Language {
        extensions: &["rb"],
        lines: &LineRules::HASH,
        syntax: RUBY_SYNTAX,
    },
    Language {
        extensions: &["nix"],
        lines: &LineRules::HASH,
        syntax: NIX_SYNTAX,
    },
    Language {
        extensions: &["toml"],
        lines: &LineRules::HASH,
        syntax: TOML_SYNTAX,
    },
    Language {
        extensions: &["yml", "yaml"],
        lines: &HASH_INDENT_LINES,
        syntax: YAML_SYNTAX,
    },
    Language {
        extensions: &["json"],
        lines: &LineRules::PLAIN,
        syntax: Syntax::PLAIN,
    },
    Language {
        extensions: &["css"],
        lines: &LineRules::PLAIN,
        syntax: CSS_SYNTAX,
    },
    Language {
        extensions: &["scss"],
        lines: &LineRules::PLAIN,
        syntax: Syntax::C_LIKE,
    },
];
