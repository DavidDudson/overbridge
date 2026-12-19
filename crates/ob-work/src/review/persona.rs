//! Reviewer persona guards (`src/persona-guard.ts`): the frontmatter of a persona skill says when it has work, so `review plan` can pick the panel from the changed
//! files and lines. Pure: text in, verdict out. A glob or expression this port does not read as TypeScript does makes the whole plan TypeScript's.

use std::collections::BTreeMap;

use regress::Regex;
use serde_json::Value;

use super::glob::Glob;

/// Which candidate files a `guard-files` match may take.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Tests {
    Include,
    Exclude,
    Only,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Model {
    Default,
    Sonnet,
}

impl Model {
    pub(super) const fn text(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::Sonnet => "sonnet",
        }
    }
}

pub(super) struct Guard {
    pub(super) paths: Vec<String>,
    pub(super) files: Vec<String>,
    pub(super) lines: Option<Regex>,
    pub(super) tests: Tests,
    pub(super) exclude: Vec<String>,
    pub(super) min_lines: Option<u64>,
    pub(super) item: bool,
    pub(super) judge_hunks: bool,
    pub(super) model: Option<Model>,
    pub(super) declared: bool,
    pub(super) extends: Option<String>,
}

/// The `key: value` lines of a file's leading `---` block; a value keeps its quotes. A later line of the same key wins.
pub(super) fn frontmatter(text: &str) -> BTreeMap<String, String> {
    let lines: Vec<&str> = text.split('\n').collect();
    let mut out = BTreeMap::new();

    if lines.first().is_none_or(|first| first.trim() != "---") {
        return out;
    }
    let end = lines
        .iter()
        .skip(1)
        .position(|line| *line == "---")
        .map(|at| at.saturating_add(1));

    for line in lines.get(1..end.unwrap_or(lines.len())).unwrap_or_default() {
        if line.contains(['\r', '\u{2028}', '\u{2029}']) {
            continue;
        }
        let key_len = line
            .char_indices()
            .find(|(_, found)| !(found.is_ascii_alphanumeric() || matches!(found, '_' | '-')))
            .map_or(line.len(), |(at, _)| at);

        if key_len == 0 || line.get(key_len..key_len.saturating_add(1)) != Some(":") {
            continue;
        }
        out.insert(
            line.get(..key_len).unwrap_or_default().to_owned(),
            line.get(key_len.saturating_add(1)..)
                .unwrap_or_default()
                .trim()
                .to_owned(),
        );
    }

    out
}

/// The frontmatter values of one persona, read as JSON, with the messages for those that are not what their key takes.
struct Reader<'front> {
    front: &'front BTreeMap<String, String>,
    errors: Vec<String>,
}

impl Reader<'_> {
    fn json(&mut self, key: &str) -> Option<Value> {
        let raw = self.front.get(key)?;

        serde_json::from_str(raw).map_or_else(
            |_| {
                self.errors.push(format!("{key}: not valid JSON"));
                None
            },
            Some,
        )
    }

    fn list(&mut self, key: &str) -> Vec<String> {
        match self.json(key) {
            None => Vec::new(),
            Some(Value::Array(items)) if items.iter().all(Value::is_string) => items
                .iter()
                .filter_map(|item| item.as_str().map(str::to_owned))
                .collect(),
            Some(_) => {
                self.errors
                    .push(format!("{key}: expected a JSON list of strings"));
                Vec::new()
            }
        }
    }

    fn flag(&mut self, key: &str) -> bool {
        self.json(key) == Some(Value::Bool(true))
    }

    fn extends(&mut self) -> Option<String> {
        let declared = self.front.get("extends")?;
        let unquoted = declared
            .trim_start_matches(['"', '\''])
            .trim_end_matches(['"', '\'']);
        let name = unquoted.strip_prefix("persona-").unwrap_or(unquoted);

        if is_persona_name(name) {
            return Some(name.to_owned());
        }
        self.errors
            .push("extends: expected a persona name".to_owned());

        None
    }

    fn model(&mut self) -> Option<Model> {
        match self.front.get("panel-model").map(String::as_str) {
            Some("default") => Some(Model::Default),
            Some("sonnet") => Some(Model::Sonnet),
            Some(_) => {
                self.errors
                    .push("panel-model: expected default or sonnet".to_owned());
                None
            }
            None => None,
        }
    }

    fn lines(&mut self) -> Option<Regex> {
        let message = "guard-lines: expected a JSON string holding a valid regular expression";
        let found = self.json("guard-lines")?;
        let compiled = found.as_str().and_then(|pattern| Regex::new(pattern).ok());

        if compiled.is_none() {
            self.errors.push(message.to_owned());
        }

        compiled
    }

    fn tests(&mut self) -> Tests {
        let found = self.json("guard-tests");

        match found.as_ref().map(Value::as_str) {
            None | Some(Some("include")) => Tests::Include,
            Some(Some("exclude")) => Tests::Exclude,
            Some(Some("only")) => Tests::Only,
            Some(_) => {
                self.errors
                    .push("guard-tests: expected \"include\", \"exclude\" or \"only\"".to_owned());
                Tests::Include
            }
        }
    }

    fn min_lines(&mut self) -> Option<u64> {
        let number = self.json("guard-min-lines")?;
        let found = whole(&number).filter(|count| *count > 0);

        if found.is_none() {
            self.errors
                .push("guard-min-lines: expected a whole number above 0".to_owned());
        }

        found
    }
}

/// A whole number a JSON value holds, written as an integer or with a zero fraction (`3` and `3.0`).
pub(super) fn whole(value: &Value) -> Option<u64> {
    value.as_u64().or_else(|| {
        let found = value.as_f64()?;

        (found.fract() == 0.0 && (0.0..9.0e15).contains(&found))
            .then(|| format!("{found:.0}").parse().ok())?
    })
}

/// A guard and a message for each value that is not what its key takes, in the order TypeScript reports them.
pub(super) fn parse_guard(front: &BTreeMap<String, String>) -> (Guard, Vec<String>) {
    let mut reader = Reader {
        front,
        errors: Vec::new(),
    };
    let paths = reader.list("guard-paths");
    let files = reader.list("guard-files");
    let exclude = reader.list("guard-exclude");
    let item = reader.flag("guard-item");
    let judge_hunks = reader.flag("judge-hunks");
    let declared = [
        "guard-paths",
        "guard-files",
        "guard-lines",
        "guard-tests",
        "guard-exclude",
        "guard-min-lines",
        "guard-item",
    ]
    .iter()
    .any(|key| front.contains_key(*key));
    let extends = reader.extends();
    let model = reader.model();
    let lines = reader.lines();
    let tests = reader.tests();
    let min_lines = reader.min_lines();
    let guard = Guard {
        paths,
        files,
        lines,
        tests,
        exclude,
        min_lines,
        item,
        judge_hunks,
        model,
        declared,
        extends,
    };

    (guard, reader.errors)
}

/// `^[a-z0-9][a-z0-9-]*$`.
fn is_persona_name(name: &str) -> bool {
    let mut chars = name.chars();

    chars
        .next()
        .is_some_and(|first| first.is_ascii_lowercase() || first.is_ascii_digit())
        && chars.all(|found| found.is_ascii_lowercase() || found.is_ascii_digit() || found == '-')
}

pub(super) struct ChangedFile {
    pub(super) path: String,
    /// The content of each added or removed line, without its `+`/`-`.
    pub(super) lines: Vec<String>,
}

/// The changed files of a unified diff with their changed lines; `names` fixes which files and in what order, so a file with no hunks still appears.
pub(super) fn changed_files(patch: &str, names: &[&str]) -> Vec<ChangedFile> {
    let mut files: Vec<ChangedFile> = Vec::new();

    for name in names {
        if !files.iter().any(|file| file.path == *name) {
            files.push(ChangedFile {
                path: (*name).to_owned(),
                lines: Vec::new(),
            });
        }
    }
    let mut current: Option<usize> = None;
    let mut in_hunk = false;

    for line in patch.split('\n') {
        if let Some(rest) = line.strip_prefix("diff --git a/") {
            let header_path = rest.rfind(" b/").map_or(rest, |cut| {
                rest.get(cut.saturating_add(3)..).unwrap_or_default()
            });

            current = files.iter().position(|file| file.path == header_path);
            in_hunk = false;
        } else if line.starts_with("@@") {
            in_hunk = true;
        } else if in_hunk
            && let Some(at) = current
            && (line.starts_with('+') || line.starts_with('-'))
            && let Some(file) = files.get_mut(at)
        {
            file.lines
                .push(line.get(1..).unwrap_or_default().to_owned());
        }
    }

    files
}

/// Globs of test, mock, fixture and story files.
const TEST_GLOBS: [&str; 14] = [
    "**/*.test.*",
    "**/*.spec.*",
    "**/*_test.*",
    "**/test_*.py",
    "**/test/**",
    "**/tests/**",
    "**/__tests__/**",
    "**/__mocks__/**",
    "**/*Test.kt",
    "**/*Test.java",
    "**/*IT.kt",
    "**/*IT.java",
    "**/*.stories.*",
    "**/fixtures/**",
];

/// Whether `path` matches any of `patterns`; None when one does not compile.
fn matches_any(path: &str, patterns: &[String]) -> Option<bool> {
    let mut found = false;

    for pattern in patterns {
        found |= Glob::new(pattern)?.matches(path);
    }

    Some(found)
}

fn is_test_file(path: &str) -> bool {
    TEST_GLOBS
        .iter()
        .any(|pattern| Glob::new(pattern).is_some_and(|glob| glob.matches(path)))
}

pub(super) struct Verdict {
    pub(super) run: bool,
    pub(super) reason: Option<String>,
}

const fn run() -> Verdict {
    Verdict {
        run: true,
        reason: None,
    }
}

const fn skip(reason: String) -> Verdict {
    Verdict {
        run: false,
        reason: Some(reason),
    }
}

/// Whether a persona with `guard` has work on `files`. None when a glob does not compile.
pub(super) fn match_guard(guard: &Guard, files: &[ChangedFile], has_item: bool) -> Option<Verdict> {
    if guard.item && !has_item {
        return Some(skip("no work item resolves for this branch".to_owned()));
    }
    let changed: usize = files.iter().map(|file| file.lines.len()).sum();

    if let Some(min) = guard.min_lines
        && u64::try_from(changed).unwrap_or(u64::MAX) < min
    {
        return Some(skip(format!("only {changed} changed lines (needs {min})")));
    }

    if guard.paths.is_empty() && guard.files.is_empty() {
        return Some(run());
    }

    for file in files {
        if matches_any(&file.path, &guard.paths)? {
            return Some(run());
        }
    }
    let candidates = candidates(guard, files)?;

    if guard.files.is_empty() || candidates.is_empty() {
        return Some(skip("no changed file matches its guard".to_owned()));
    }

    if let Some(lines) = &guard.lines
        && !candidates
            .iter()
            .any(|file| file.lines.iter().any(|line| lines.find(line).is_some()))
    {
        return Some(skip("no changed line matches its guard".to_owned()));
    }

    Some(run())
}

/// The files its `files` globs pick, less `exclude` and the kinds of file `tests` leaves out. None when a glob does not compile.
fn candidates<'files>(
    guard: &Guard,
    files: &'files [ChangedFile],
) -> Option<Vec<&'files ChangedFile>> {
    let mut found = Vec::new();

    for file in files {
        if !guard.files.is_empty() && !matches_any(&file.path, &guard.files)? {
            continue;
        }

        if matches_any(&file.path, &guard.exclude)? {
            continue;
        }
        let test = is_test_file(&file.path);
        let keep = match guard.tests {
            Tests::Only => test,
            Tests::Exclude => !test,
            Tests::Include => true,
        };

        if keep {
            found.push(file);
        }
    }

    Some(found)
}
