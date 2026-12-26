//! Which syntax grammar colours a file; obd reads it to send a file's text, the GUI to parse it.

/// One per grammar the GUI links.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Grammar {
    Rust,
    TypeScript,
    Tsx,
    JavaScript,
    Json,
    Toml,
    Yaml,
    Markdown,
    Shell,
    Nix,
}

/// A file over this is coloured hunk by hunk: parsing more in one piece would overrun a frame.
pub const MAX_WHOLE_BYTES: usize = 96 * 1024;

const EXTENSIONS: [(&str, Grammar); 18] = [
    ("rs", Grammar::Rust),
    ("ts", Grammar::TypeScript),
    ("mts", Grammar::TypeScript),
    ("cts", Grammar::TypeScript),
    ("tsx", Grammar::Tsx),
    ("js", Grammar::JavaScript),
    ("mjs", Grammar::JavaScript),
    ("cjs", Grammar::JavaScript),
    ("jsx", Grammar::JavaScript),
    ("json", Grammar::Json),
    ("toml", Grammar::Toml),
    ("yaml", Grammar::Yaml),
    ("yml", Grammar::Yaml),
    ("md", Grammar::Markdown),
    ("sh", Grammar::Shell),
    ("bash", Grammar::Shell),
    ("zsh", Grammar::Shell),
    ("nix", Grammar::Nix),
];

impl Grammar {
    pub const ALL: [Self; 10] = [
        Self::Rust,
        Self::TypeScript,
        Self::Tsx,
        Self::JavaScript,
        Self::Json,
        Self::Toml,
        Self::Yaml,
        Self::Markdown,
        Self::Shell,
        Self::Nix,
    ];

    /// By the extension; `None` draws plain.
    #[must_use]
    pub fn for_path(path: &str) -> Option<Self> {
        let (_, extension) = path.rsplit_once('.')?;
        EXTENSIONS
            .iter()
            .find(|(known, _)| *known == extension)
            .map(|(_, grammar)| *grammar)
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn a_path_names_its_grammar_by_extension() {
        let named = ["web/a.tsx", ".github/ci.yml", "a.txt", "justfile"].map(Grammar::for_path);

        assert_eq!(named, [Some(Grammar::Tsx), Some(Grammar::Yaml), None, None]);
    }
}
