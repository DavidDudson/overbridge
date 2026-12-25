use std::sync::LazyLock;

use ob_glob::{Paths, before_word_ext};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Family {
    Slashes,
    Hash,
    Html,
    Dashes,
}

static PROSE: LazyLock<Paths> =
    LazyLock::new(|| Paths::any_case(&["**/*.{md,mdx,markdown,rst,adoc}"]));
static DOCS_DIR: LazyLock<Paths> = LazyLock::new(|| Paths::any_case(&["**/{doc,docs}/**"]));
static README: LazyLock<Paths> = LazyLock::new(|| Paths::any_case(&["**/{README,CHANGELOG}"]));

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

/// Takes no comment: a README, CHANGELOG, or non-code under a `doc` or `docs` folder.
pub(crate) fn is_docs_path(path: &str) -> bool {
    let prose = PROSE.is_match(path);
    let code = family_of(path).is_some() && !prose;

    !code && DOCS_DIR.is_match(path)
        || README.is_match(path)
        || before_word_ext(path).is_some_and(|stem| README.is_match(stem))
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
