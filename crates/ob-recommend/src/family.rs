//! The comment syntax of a file and the paths that take no comment.
/// How a file marks a comment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Family {
    Slashes,
    Hash,
    Html,
    Dashes,
}

const SLASHES: &[&str] = &[
    "ts", "tsx", "js", "jsx", "mjs", "cjs", "mts", "cts", "jsonc", "java", "kt", "kts", "scala",
    "c", "h", "cc", "cpp", "hpp", "cs", "go", "rs", "swift", "dart", "php", "css", "scss", "less",
    "vue", "svelte", "proto",
];
const HASH: &[&str] = &[
    "sh",
    "bash",
    "zsh",
    "py",
    "rb",
    "pl",
    "nix",
    "yml",
    "yaml",
    "toml",
    "tf",
    "r",
    "ex",
    "exs",
    "conf",
    "ini",
    "dockerfile",
    "mk",
    "makefile",
    "gitignore",
    "dockerignore",
];
const HTML: &[&str] = &["html", "htm", "xml", "md", "mdx", "svg"];
const DASHES: &[&str] = &["sql", "lua", "hs", "elm"];

fn extension(path: &str) -> String {
    let name = path.rsplit('/').next().unwrap_or(path).to_lowercase();

    match name.rsplit_once('.') {
        Some((_, ext)) => ext.to_owned(),
        None => name,
    }
}

/// The comment family of `path`, none for a type with no known syntax.
pub(crate) fn family_of(path: &str) -> Option<Family> {
    let ext = extension(path);
    let ext = ext.as_str();

    [
        (SLASHES, Family::Slashes),
        (HASH, Family::Hash),
        (HTML, Family::Html),
        (DASHES, Family::Dashes),
    ]
    .into_iter()
    .find_map(|(exts, family)| exts.contains(&ext).then_some(family))
}

/// A README, CHANGELOG or a file that is not code under a `doc` or `docs` folder.
pub(crate) fn is_docs_path(path: &str) -> bool {
    let lower = path.to_lowercase();
    let mut segments = lower.split('/').collect::<Vec<_>>();
    let last = segments.pop().unwrap_or_default();

    let prose = ["md", "mdx", "markdown", "rst", "adoc"].contains(&extension(path).as_str());
    let code = family_of(path).is_some() && !prose;

    !code
        && segments
            .iter()
            .any(|name| *name == "doc" || *name == "docs")
        || is_readme_name(last)
}

fn is_readme_name(name: &str) -> bool {
    let stem = match name.split_once('.') {
        Some((stem, ext)) if is_word(ext) => stem,
        Some(_) => return false,
        None => name,
    };

    stem == "readme" || stem == "changelog"
}

fn is_word(text: &str) -> bool {
    !text.is_empty()
        && text
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    #[test]
    fn a_path_has_the_family_of_its_extension() {
        let table = [
            ("a.ts", Some(Family::Slashes)),
            ("DIR/A.TS", Some(Family::Slashes)),
            ("Dockerfile", Some(Family::Hash)),
            ("Makefile", Some(Family::Hash)),
            (".gitignore", Some(Family::Hash)),
            ("a.b.py", Some(Family::Hash)),
            ("page.HTML", Some(Family::Html)),
            ("q.sql", Some(Family::Dashes)),
            ("x.bin", None),
            ("LICENSE", None),
        ];

        for (path, want) in table {
            assert_eq!(family_of(path), want, "{path}");
        }
    }

    #[test]
    fn readme_changelog_and_docs_folders_take_no_comment() {
        let table = [
            ("README", true),
            ("sub/readme.md", true),
            ("CHANGELOG.txt", true),
            ("readme.draft.md", false),
            ("READMEFIRST.md", false),
            ("docs/a.md", true),
            ("a/Doc/b/c.txt", true),
            ("docs/a.ts", false),
            ("mydocs/a.ts", false),
            ("src/docs", false),
            ("src/a.ts", false),
        ];

        for (path, want) in table {
            assert_eq!(is_docs_path(path), want, "{path}");
        }
    }
}
