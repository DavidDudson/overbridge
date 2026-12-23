//! Agent instruction files are exempt from every noise rule.

use std::collections::{HashMap, HashSet};

use ob_diff::{
    AnalyzedFile, DiffError, FileDiff, FileFacts, FocusOptions, LineKind, Noise, Token, analyze,
    changes, focused_diff, is_instruction_file, parse_diff, side_rows,
};

/// One run of changed lines, between a line of context either side.
type Edit<'a> = (&'a [&'a str], &'a [&'a str]);

fn modified(path: &str, edits: &[Edit<'_>]) -> String {
    let mut body = String::new();

    for (removed, added) in edits {
        let header = format!(
            "@@ -1,{} +1,{} @@\n keep\n",
            removed.len().saturating_add(2),
            added.len().saturating_add(2)
        );

        body.push_str(&header);
        body.extend(removed.iter().map(|line| format!("-{line}\n")));
        body.extend(added.iter().map(|line| format!("+{line}\n")));
        body.push_str(" tail\n");
    }

    format!("diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n{body}")
}

fn renamed(from: &str, to: &str) -> String {
    format!(
        "diff --git a/{from} b/{to}\nsimilarity index 100%\nrename from {from}\nrename to {to}\n"
    )
}

/// Difft facts reporting every changed line, with a token for each word of `words` on it.
fn facts(files: &[FileDiff], words: &[(&str, &str)]) -> HashMap<String, FileFacts> {
    files
        .iter()
        .map(|file| {
            let mut found = FileFacts {
                old_changed: HashSet::new(),
                new_changed: HashSet::new(),
                old_comment: HashSet::new(),
                new_comment: HashSet::new(),
                old_tokens: Some(HashMap::new()),
                new_tokens: Some(HashMap::new()),
            };

            for line in file.hunks.iter().flat_map(|hunk| &hunk.lines) {
                let (changed, tokens) = match line.kind {
                    LineKind::Context => continue,
                    LineKind::Removed => (&mut found.old_changed, &mut found.old_tokens),
                    LineKind::Added => (&mut found.new_changed, &mut found.new_tokens),
                };
                let on_line = line
                    .text
                    .split_whitespace()
                    .filter_map(|word| words.iter().find(|(text, _)| *text == word))
                    .map(|(text, kind)| Token {
                        text: (*text).to_owned(),
                        kind: (*kind).to_owned(),
                    })
                    .collect();

                changed.insert(line.no);

                if line
                    .text
                    .split_whitespace()
                    .any(|word| words.contains(&(word, "comment")))
                {
                    match line.kind {
                        LineKind::Removed => found.old_comment.insert(line.no),
                        LineKind::Context | LineKind::Added => found.new_comment.insert(line.no),
                    };
                }
                tokens.get_or_insert_default().insert(line.no, on_line);
            }

            (file.path.clone(), found)
        })
        .collect()
}

struct Case {
    kind: Noise,
    /// The diff with `{}` paths filled by the directory under test.
    diff: fn(&str) -> String,
    words: &'static [(&'static str, &'static str)],
    globs: &'static [&'static str],
}

fn case(kind: Noise, diff: fn(&str) -> String) -> Case {
    Case {
        kind,
        diff,
        words: &[],
        globs: &[],
    }
}

fn analyzed(case: &Case, diff: &str) -> Result<Vec<AnalyzedFile>, DiffError> {
    let files = parse_diff(diff)?;
    let options = FocusOptions {
        facts: if case.words.is_empty() {
            HashMap::new()
        } else {
            facts(&files, case.words)
        },
        generated: case.globs.iter().map(|glob| (*glob).to_owned()).collect(),
        ..FocusOptions::default()
    };

    analyze(&files, &options)
}

fn tagged(files: &[AnalyzedFile], kind: Noise) -> bool {
    files.iter().any(|file| {
        file.noise == Some(kind) || changes(file).any(|change| change.noise == Some(kind))
    })
}

fn untagged(files: &[AnalyzedFile]) -> bool {
    files.iter().all(|file| {
        !is_instruction_file(&file.path) && !is_instruction_file(&file.old_path)
            || file.noise.is_none() && changes(file).all(|change| change.noise.is_none())
    })
}

const MOVED: [&str; 3] = [
    "const first = loadTheSettings();",
    "const second = loadTheAccounts();",
    "const third = loadTheSessions();",
];

/// `{dir}` is `.claude/rules/` for the instruction run and empty for the control, whose files are plain text.
fn name(dir: &str, stem: &str) -> String {
    if dir.is_empty() {
        format!("{stem}.txt")
    } else {
        format!("{dir}{stem}.md")
    }
}

fn cases() -> Vec<Case> {
    vec![
        Case {
            globs: &["**/a.*"],
            ..case(Noise::Generated, |dir| {
                modified(&name(dir, "a"), &[(&["old"], &["new"])])
            })
        },
        case(Noise::Renamed, |dir| {
            renamed(&name(dir, "a"), &name(dir, "b"))
        }),
        case(Noise::Mode, |dir| {
            let path = name(dir, "a");

            format!("diff --git a/{path} b/{path}\nold mode 100644\nnew mode 100755\n")
        }),
        case(Noise::Format, |dir| {
            modified(
                &name(dir, "a"),
                &[(&["run  the tests"], &["run the tests"])],
            )
        }),
        case(Noise::Docs, |dir| {
            let path = if dir.is_empty() {
                "docs/guide.md".to_owned()
            } else {
                name(dir, "a")
            };

            modified(&path, &[(&["old"], &["new"])])
        }),
        case(Noise::Tests, |dir| {
            let path = name(dir, "tests/a");

            format!(
                "diff --git a/{path} b/{path}\nnew file mode 100644\n--- /dev/null\n+++ b/{path}\n@@ -0,0 +1 @@\n+new\n"
            )
        }),
        // no imports row: only a language with an import pattern has one, and no instruction file is in one
        Case {
            words: &[("aside", "comment")],
            ..case(Noise::Comments, |dir| {
                modified(&name(dir, "a"), &[(&["aside one"], &["aside two"])])
            })
        },
        case(Noise::Moved, |dir| {
            modified(&name(dir, "a"), &[(&MOVED, &[]), (&[], &MOVED)])
        }),
        case(Noise::Repeated, |dir| {
            ["a", "b", "c"]
                .map(|stem| modified(&name(dir, stem), &[(&["use npm"], &["use pnpm"])]))
                .concat()
        }),
        Case {
            words: &[("oldName", "normal"), ("newName", "normal")],
            ..case(Noise::Identifiers, |dir| {
                modified(
                    &name(dir, "a"),
                    &[
                        (&["call oldName first"], &["call newName first"]),
                        (&["then oldName again"], &["then newName again"]),
                        (&["last oldName wins"], &["last newName wins"]),
                    ],
                )
            })
        },
        Case {
            words: &[("target", "normal")],
            ..case(Noise::Threaded, |dir| {
                modified(
                    &name(dir, "a"),
                    &[
                        (&["call one"], &["call one target"]),
                        (&["call two"], &["call two target"]),
                        (&["call three"], &["call three target"]),
                    ],
                )
            })
        },
        Case {
            words: &[("export", "keyword")],
            ..case(Noise::Modifiers, |dir| {
                modified(&name(dir, "a"), &[(&["const a"], &["export const a"])])
            })
        },
        Case {
            words: &[("maxRetries", "normal")],
            ..case(Noise::Mirrors, |dir| {
                let mirror = modified(
                    &name(dir, "config.example"),
                    &[(&["maxRetries 1"], &["maxRetries 2"])],
                );

                mirror + &modified("src/config.txt", &[(&["maxRetries 3"], &["maxRetries 4"])])
            })
        },
    ]
}

#[test]
fn no_noise_rule_hides_an_instruction_file() -> Result<(), DiffError> {
    let mut failed: Vec<String> = Vec::new();

    for case in cases() {
        let control = analyzed(&case, &(case.diff)(""))?;
        let guarded = analyzed(&case, &(case.diff)(".claude/rules/"))?;

        if !tagged(&control, case.kind) || !untagged(&guarded) {
            failed.push(format!(
                "{}: control tagged {}, instruction file shown {}",
                case.kind.as_str(),
                tagged(&control, case.kind),
                untagged(&guarded)
            ));
        }
    }

    assert_eq!(failed, Vec::<String>::new());

    Ok(())
}

#[test]
fn renaming_away_from_an_instruction_file_still_shows() -> Result<(), DiffError> {
    let files = analyzed(
        &case(Noise::Renamed, |_| String::new()),
        &renamed("CLAUDE.md", "docs/notes.md"),
    )?;

    assert_eq!(
        files.iter().map(|file| file.noise).collect::<Vec<_>>(),
        [None]
    );

    Ok(())
}

/// The mini diff and the side-by-side rows of a diff, as one text each.
fn rendered(diff: &str) -> Result<[String; 2], DiffError> {
    let options = FocusOptions::default();
    let rows = analyze(&parse_diff(diff)?, &options)?
        .iter()
        .map(|file| side_rows(file, 2, 2))
        .collect::<Result<Vec<_>, _>>()?;

    Ok([focused_diff(diff, &options)?, format!("{rows:?}")])
}

#[test]
fn shows_a_new_instruction_file_whole() -> Result<(), DiffError> {
    let body = (1..=30)
        .map(|num| format!("+step {num}\n"))
        .collect::<Vec<_>>()
        .concat();
    let diff = format!(
        "diff --git a/SKILL.md b/SKILL.md\nnew file mode 100644\n--- /dev/null\n+++ b/SKILL.md\n@@ -0,0 +1,30 @@\n{body}"
    );
    let shown =
        rendered(&diff)?.map(|text| (text.contains("step 29"), text.contains("more lines")));

    assert_eq!(shown, [(true, false), (true, false)]);

    Ok(())
}

#[test]
fn says_that_an_instruction_file_changed_mode() -> Result<(), DiffError> {
    let diff = "diff --git a/.claude/commands/x.md b/.claude/commands/x.md\nold mode 100644\nnew mode 100755\n";

    assert_eq!(
        rendered(diff)?.map(|text| text.contains("mode changed")),
        [true, true]
    );

    Ok(())
}

#[test]
fn knows_an_instruction_file_by_its_path() {
    let table = [
        ("CLAUDE.md", true),
        ("docs/AGENTS.md", true),
        ("claude.local.md", true),
        (".github/copilot-instructions.md", true),
        ("web/api.instructions.md", true),
        ("plugin/skills/ship/steps.md", true),
        (".cursor/rules/style.mdc", true),
        ("style.mdc", true),
        (".cursorrules", true),
        ("app/.windsurfrules", true),
        ("docs/guide.md", false),
        ("src/commands/run.rs", false),
        (".windsurf/workflows/deploy.md", true),
        (".claude/settings.json", false),
    ];
    let got = table.map(|(path, _)| (path, is_instruction_file(path)));

    assert_eq!(got, table);
}
