//! Agent instruction files are exempt from every noise rule.

use ob_diff::{
    AnalyzedFile, DiffError, FocusOptions, Languages, Noise, analyze, changes, focused_diff,
    is_instruction_file, parse_diff, side_rows,
};

const LANGUAGES: Languages = Languages::new(&[
    ob_provider_rust::DIFF,
    ob_provider_typescript::DIFF,
    ob_provider_languages::DIFF,
]);

fn options() -> FocusOptions {
    FocusOptions {
        languages: LANGUAGES,
        ..FocusOptions::default()
    }
}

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

struct Case {
    kind: Noise,
    /// The diff with `{}` paths filled by the directory under test.
    diff: fn(&str) -> String,
    globs: &'static [&'static str],
}

fn case(kind: Noise, diff: fn(&str) -> String) -> Case {
    Case {
        kind,
        diff,
        globs: &[],
    }
}

fn analyzed(case: &Case, diff: &str) -> Result<Vec<AnalyzedFile>, DiffError> {
    let files = parse_diff(diff)?;
    let options = FocusOptions {
        generated: case.globs.iter().map(|glob| (*glob).to_owned()).collect(),
        ..options()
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

/// `{dir}` is `.claude/rules/` for the instruction run and empty for the control, whose files are TypeScript.
fn name(dir: &str, stem: &str) -> String {
    if dir.is_empty() {
        format!("{stem}.ts")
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
        case(Noise::Comments, |dir| {
            modified(&name(dir, "a"), &[(&["// aside one"], &["// aside two"])])
        }),
        case(Noise::Moved, |dir| {
            modified(&name(dir, "a"), &[(&MOVED, &[]), (&[], &MOVED)])
        }),
        case(Noise::Repeated, |dir| {
            ["a", "b", "c"]
                .map(|stem| modified(&name(dir, stem), &[(&["limit 1"], &["limit 2"])]))
                .concat()
        }),
        case(Noise::Identifiers, |dir| {
            modified(
                &name(dir, "a"),
                &[
                    (&["call oldName first"], &["call newName first"]),
                    (&["then oldName again"], &["then newName again"]),
                    (&["last oldName wins"], &["last newName wins"]),
                ],
            )
        }),
        case(Noise::Threaded, |dir| {
            modified(
                &name(dir, "a"),
                &[
                    (&["call one"], &["call one target"]),
                    (&["call two"], &["call two target"]),
                    (&["call three"], &["call three target"]),
                ],
            )
        }),
        case(Noise::Modifiers, |dir| {
            modified(&name(dir, "a"), &[(&["const a"], &["export const a"])])
        }),
        case(Noise::Mirrors, |dir| {
            let mirror = modified(&name(dir, "config.example"), &[(&[], &["maxRetries 2"])]);

            mirror + &modified("src/config.ts", &[(&[], &["maxRetries 4"])])
        }),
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

fn rendered(diff: &str) -> Result<[String; 2], DiffError> {
    let options = options();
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
