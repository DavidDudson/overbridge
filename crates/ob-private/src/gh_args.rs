//! What a `gh` command line writes: the one reading of it that overbridge's own writes and the guard share.

/// Where a written text comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    Text(String),
    /// A file the command reads.
    File(String),
    Stdin,
}

/// A `gh` command that publishes text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Write {
    /// The `owner/name` the line names; `None` when gh would take it from the folder.
    pub repo: Option<String>,
    /// Whether the line names a target at all: an `api` path outside `repos/` has no repo anywhere.
    pub from_folder: bool,
    pub fields: Vec<(String, Source)>,
}

const TEXT_FLAGS: &[(&str, &str)] = &[
    ("--title", "title"),
    ("-t", "title"),
    ("--body", "body"),
    ("-b", "body"),
    ("--notes", "notes"),
    ("-n", "notes"),
    ("--comment", "comment"),
    ("-c", "comment"),
    ("--subject", "subject"),
    ("--desc", "description"),
    ("--description", "description"),
    ("--head", "branch"),
    ("--add-label", "label"),
    ("--label", "label"),
];
const FILE_FLAGS: &[(&str, &str)] = &[
    ("--body-file", "body"),
    ("-F", "body"),
    ("--notes-file", "notes"),
];

/// The verbs that publish, by noun.
const WRITES: &[(&str, &[&str])] = &[
    (
        "issue",
        &["create", "new", "edit", "comment", "close", "reopen"],
    ),
    (
        "pr",
        &[
            "create", "new", "edit", "comment", "close", "reopen", "review", "merge",
        ],
    ),
    ("release", &["create", "new", "edit", "upload"]),
    ("label", &["create", "edit"]),
    ("repo", &["create", "new", "edit"]),
    ("gist", &["create", "new", "edit"]),
    ("discussion", &["create", "edit", "comment"]),
];

/// `--flag=value` and `--flag value` alike, as (flag, value).
fn options<'a>(args: &'a [&'a str]) -> impl Iterator<Item = (&'a str, &'a str)> {
    args.iter().enumerate().filter_map(|(at, word)| {
        if !word.starts_with('-') {
            return None;
        }
        match word.split_once('=') {
            Some((flag, value)) if word.starts_with("--") => Some((flag, value)),
            _ => Some((*word, *args.get(at.checked_add(1)?)?)),
        }
    })
}

/// Whether an `--input` document is a GraphQL query that changes nothing.
#[must_use]
pub fn graphql_read(document: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(document)
        .ok()
        .and_then(|value| Some(!value.get("query")?.as_str()?.contains("mutation")))
        .unwrap_or(false)
}

/// The write the words after `gh` make; `None` for a read.
#[must_use]
pub fn write(args: &[&str]) -> Option<Write> {
    let repo = options(args)
        .find(|(flag, _)| matches!(*flag, "-R" | "--repo"))
        .map(|(_, value)| slug(value));
    let words: Vec<&str> = args
        .iter()
        .enumerate()
        .filter(|&(at, word)| {
            let after_repo = at
                .checked_sub(1)
                .and_then(|before| args.get(before))
                .is_some_and(|before| matches!(*before, "-R" | "--repo"));
            !word.starts_with('-') && !after_repo
        })
        .map(|(_, word)| *word)
        .collect();

    match words.as_slice() {
        ["api", path, ..] => api(path, args),
        ["stack", "submit", ..] => Some(Write {
            repo,
            from_folder: true,
            fields: Vec::new(),
        }),
        [noun, verb, ..]
            if WRITES
                .iter()
                .any(|(name, verbs)| name == noun && verbs.contains(verb)) =>
        {
            Some(Write {
                repo,
                from_folder: true,
                fields: flags(noun, args),
            })
        }
        _ => None,
    }
}

fn flags(noun: &str, args: &[&str]) -> Vec<(String, Source)> {
    options(args)
        .filter_map(|(flag, value)| {
            // `release` spells its notes file `-F`, the same letter as a body file.
            let file = FILE_FLAGS.iter().find(|(name, _)| *name == flag);
            if let Some((_, field)) = file {
                let field = if noun == "release" { "notes" } else { field };
                let source = if value == "-" {
                    Source::Stdin
                } else {
                    Source::File(value.to_owned())
                };
                return Some((field.to_owned(), source));
            }
            TEXT_FLAGS
                .iter()
                .find(|(name, _)| *name == flag)
                .map(|(_, field)| ((*field).to_owned(), Source::Text(value.to_owned())))
        })
        .collect()
}

/// An `api` call that sends fields or names a writing method.
fn api(path: &str, args: &[&str]) -> Option<Write> {
    let mut fields: Vec<(String, Source)> = Vec::new();
    for (flag, value) in options(args) {
        match flag {
            "--input" => fields.push((
                "input".to_owned(),
                if value == "-" {
                    Source::Stdin
                } else {
                    Source::File(value.to_owned())
                },
            )),
            "-f" | "--raw-field" | "-F" | "--field" => {
                let (name, text) = value.split_once('=').unwrap_or((value, ""));
                let source = match text.strip_prefix('@') {
                    // only the typed flags read a file
                    Some("-") if matches!(flag, "-F" | "--field") => Source::Stdin,
                    Some(file) if matches!(flag, "-F" | "--field") => Source::File(file.to_owned()),
                    _ => Source::Text(text.to_owned()),
                };
                fields.push((name.to_owned(), source));
            }
            _ => {}
        }
    }
    let method = options(args)
        .find(|(flag, _)| matches!(*flag, "-X" | "--method"))
        .map(|(_, value)| value.to_ascii_uppercase());
    let writes = match method.as_deref() {
        Some("GET" | "HEAD") => false,
        Some(_) => true,
        None => !fields.is_empty(),
    };
    let query_only = path == "graphql"
        && fields.iter().any(|(name, source)| {
            name == "query" && matches!(source, Source::Text(text) if !text.contains("mutation"))
        });

    (writes && !query_only).then(|| {
        let mut parts = path.trim_start_matches('/').split('/');
        let repo = match (parts.next(), parts.next(), parts.next()) {
            (Some("repos"), Some(owner), Some(name)) => Some(format!("{owner}/{name}")),
            _ => None,
        };
        // `{owner}/{repo}` is filled in from the folder
        let filled = repo.as_deref().is_some_and(|slug| !slug.contains('{'));

        Write {
            from_folder: repo.is_some() && !filled,
            repo: repo.filter(|_| filled),
            fields,
        }
    })
}

/// `owner/name` from what `-R` takes: a slug, a host-qualified slug or a URL.
fn slug(value: &str) -> String {
    let value = value.trim_end_matches('/').trim_end_matches(".git");
    let mut parts = value.rsplit(['/', ':']);
    let name = parts.next().unwrap_or_default();

    parts
        .next()
        .map_or_else(|| value.to_owned(), |owner| format!("{owner}/{name}"))
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::{Source, write};

    fn text(value: &str) -> Source {
        Source::Text(value.to_owned())
    }

    #[rstest]
    #[case::create(
        &["issue", "create", "-R", "o/r", "--title", "T", "--body=B"],
        Some("o/r"),
        vec![("title", text("T")), ("body", text("B"))]
    )]
    #[case::body_file(
        &["pr", "edit", "7", "--body-file", "b.md"],
        None,
        vec![("body", Source::File("b.md".to_owned()))]
    )]
    #[case::stdin(&["pr", "comment", "7", "-F", "-"], None, vec![("body", Source::Stdin)])]
    #[case::api(
        &["api", "repos/o/r/issues", "-f", "title=T", "-F", "body=@b.md"],
        Some("o/r"),
        vec![("title", text("T")), ("body", Source::File("b.md".to_owned()))]
    )]
    fn reads_what_a_write_publishes(
        #[case] args: &[&str],
        #[case] repo: Option<&str>,
        #[case] fields: Vec<(&str, Source)>,
    ) {
        let got = write(args).unwrap();

        let want: Vec<(String, Source)> = fields
            .into_iter()
            .map(|(name, source)| (name.to_owned(), source))
            .collect();
        assert_eq!((got.repo.as_deref(), got.fields), (repo, want));
    }

    #[rstest]
    #[case::view(&["issue", "view", "7"])]
    #[case::api_get(&["api", "repos/o/r/issues"])]
    #[case::explicit_get(&["api", "-X", "GET", "search/issues", "-f", "q=x"])]
    #[case::query(&["api", "graphql", "-f", "query={ viewer { login } }"])]
    fn a_read_is_no_write(#[case] args: &[&str]) {
        assert_eq!(write(args), None);
    }
}
