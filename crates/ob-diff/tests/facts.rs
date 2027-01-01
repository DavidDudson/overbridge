//! The verdicts that need to know what a word is, from the diff text alone.

use ob_diff::{DiffError, FocusOptions, Languages, Noise, analyze, changes, parse_diff};
use ob_lang::{Language, LineRules, Syntax};
use pretty_assertions::assert_eq;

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
    let mut diff = format!("diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n");

    for (removed, added) in edits {
        let old = removed.len().saturating_add(2);
        let new = added.len().saturating_add(2);
        diff.extend([
            "@@ -1,",
            &old.to_string(),
            " +1,",
            &new.to_string(),
            " @@\n keep\n",
        ]);
        diff.extend(removed.iter().flat_map(|line| ["-", line, "\n"]));
        diff.extend(added.iter().flat_map(|line| ["+", line, "\n"]));
        diff.push_str(" tail\n");
    }

    diff
}

/// Each change block: its noise, or the lines still shown with `-` and `+`.
fn verdicts(diff: &str) -> Result<Vec<String>, DiffError> {
    let files = analyze(&parse_diff(diff)?, &options())?;

    Ok(files
        .iter()
        .flat_map(changes)
        .map(|change| {
            change.noise.map_or_else(
                || {
                    let gone = change
                        .removed
                        .iter()
                        .map(|line| format!("-{}", line.trim()));
                    let came = change.added.iter().map(|line| format!("+{}", line.trim()));

                    gone.chain(came).collect::<Vec<_>>().join(" ")
                },
                |noise| noise.as_str().to_owned(),
            )
        })
        .collect())
}

struct Case {
    name: &'static str,
    path: &'static str,
    edits: &'static [Edit<'static>],
    want: &'static [&'static str],
}

const CASES: &[Case] = &[
    Case {
        name: "a name changed one way three times",
        path: "a.rs",
        edits: &[
            (&["use_it(old_name, 0);"], &["use_it(new_name, 0);"]),
            (&["use_it(old_name, 1);"], &["use_it(new_name, 1);"]),
            (&["use_it(old_name, 2);"], &["use_it(new_name, 2);"]),
        ],
        want: &["identifiers", "identifiers", "identifiers"],
    },
    Case {
        name: "a keyword swapped is no rename",
        path: "a.ts",
        edits: &[
            (&["let a = 1;"], &["var a = 1;"]),
            (&["let b = 2;"], &["var b = 2;"]),
            (&["let c = 3;"], &["var c = 3;"]),
        ],
        want: &[
            "-let a = 1; +var a = 1;",
            "-let b = 2; +var b = 2;",
            "-let c = 3; +var c = 3;",
        ],
    },
    Case {
        name: "a new argument threaded through",
        path: "a.py",
        edits: &[
            (&["call0(a)"], &["call0(a, target)"]),
            (&["call1(a)"], &["call1(a, target)"]),
            (&["call2(a)"], &["call2(a, target)"]),
        ],
        want: &["-call0(a) +call0(a, target)", "threaded", "threaded"],
    },
    Case {
        name: "a modifier added",
        path: "a.ts",
        edits: &[(&["const x = 1;"], &["export const x = 1;"])],
        want: &["modifiers"],
    },
    Case {
        name: "a trailing comment edited",
        path: "a.rs",
        edits: &[(&["run(); // once"], &["run(); // twice"])],
        want: &["comments"],
    },
    Case {
        name: "a trailing comment added",
        path: "a.go",
        edits: &[(&["run()"], &["run() // why"])],
        want: &["comments"],
    },
    Case {
        name: "a comment mark inside a string is code",
        path: "a.ts",
        edits: &[(&["get('//a');"], &["get('//b');"])],
        want: &["-get('//a'); +get('//b');"],
    },
    Case {
        name: "a re-indented line drops out of a block that changes",
        path: "a.ts",
        edits: &[(&["  one();", "two(1);"], &["      one();", "two(2);"])],
        want: &["-two(1); +two(2);"],
    },
    Case {
        name: "blank lines in new code stay",
        path: "a.ts",
        edits: &[(&["one();"], &["two();", "", "three();"])],
        want: &["-one(); +two(); + +three();"],
    },
    Case {
        name: "a line joined after return stays",
        path: "a.ts",
        edits: &[(&["return", "  value;"], &["return value;"])],
        want: &["-return -value; +return value;"],
    },
    Case {
        name: "python indentation is code",
        path: "a.py",
        edits: &[(&["    done()"], &["done()"])],
        want: &["-done() +done()"],
    },
    Case {
        name: "a space that splits a shell path stays",
        path: "a.sh",
        edits: &[(&["rm -rf /tmp/x/", "n=1"], &["rm -rf /tmp/x /", "n=2"])],
        want: &["-rm -rf /tmp/x/ -n=1 +rm -rf /tmp/x / +n=2"],
    },
    Case {
        name: "an added python comment line is a comment",
        path: "a.py",
        edits: &[(&[], &["    # explain"])],
        want: &["comments"],
    },
    Case {
        name: "a comment mark in a heredoc is content",
        path: "a.sh",
        edits: &[(&["cat <<EOF", "# old"], &["cat <<EOF", "# new"])],
        want: &["-cat <<EOF -# old +cat <<EOF +# new"],
    },
    Case {
        name: "a heading in a yaml block is content",
        path: "a.yml",
        edits: &[(&["body: |", "  # Old"], &["body: |", "  # New"])],
        want: &["-body: | -# Old +body: | +# New"],
    },
    Case {
        name: "a url in unquoted css is not a comment",
        path: "a.scss",
        edits: &[(&["a: url(https://a.com);"], &["a: url(https://b.com);"])],
        want: &["-a: url(https://a.com); +a: url(https://b.com);"],
    },
    Case {
        name: "a shell export is no modifier",
        path: "a.sh",
        edits: &[(&["T=1"], &["export T=1"])],
        want: &["-T=1 +export T=1"],
    },
];

type Lines = &'static [&'static str];

#[test]
fn a_change_that_looks_like_noise_stays() -> Result<(), DiffError> {
    let cases: [(&str, Lines, Lines); 7] = [
        (
            "a.py",
            &["import os; os.remove(a)"],
            &["import os; os.remove(b)"],
        ),
        (
            "a.py",
            &["from os import sep; wipe(a)"],
            &["from os import sep; wipe(b)"],
        ),
        (
            "a.cs",
            &["using var f = File.OpenRead(a);"],
            &["using var f = File.OpenRead(b);"],
        ),
        (
            "a.cs",
            &["using (var t = db.Begin(a))"],
            &["using (var t = db.Begin(b))"],
        ),
        ("a.cs", &["using var f = a;"], &["using var f = b;"]),
        (
            "a.ts",
            &["const s = `", "hello   world", "`;"],
            &["const s = `", "hello world", "`;"],
        ),
        (
            "a.py",
            &["s = \"\"\"", "a   b", "\"\"\""],
            &["s = \"\"\"", "a b", "\"\"\""],
        ),
    ];

    for (path, removed, added) in cases {
        let got = verdicts(&modified(path, &[(removed, added)]))?;

        assert!(
            got.iter().all(|verdict| verdict.starts_with(['-', '+'])),
            "{path} {removed:?} {got:?}"
        );
    }

    Ok(())
}

#[test]
fn imports_and_layout_are_still_noise() -> Result<(), DiffError> {
    let cases: [(&str, Lines, Lines, &str); 5] = [
        ("a.py", &["import os"], &["import sys  # why"], "imports"),
        (
            "a.cs",
            &["using System.IO;"],
            &["using System.Linq;"],
            "imports",
        ),
        (
            "a.cs",
            &["using Map = A.Map<int, B>;"],
            &["global using static A.B;"],
            "imports",
        ),
        (
            "a.java",
            &["import static a.B.c;"],
            &["import a.b.*;"],
            "imports",
        ),
        (
            "a.ts",
            &["f(a,   \"x  y\");"],
            &["f(a, \"x  y\");"],
            "format",
        ),
    ];

    for (path, removed, added, want) in cases {
        assert_eq!(
            verdicts(&modified(path, &[(removed, added)]))?,
            [want],
            "{path} {removed:?}"
        );
    }

    Ok(())
}

#[test]
fn a_string_left_open_by_the_hunk_is_not_reformatted() -> Result<(), DiffError> {
    let diff = "diff --git a/a.ts b/a.ts\n--- a/a.ts\n+++ b/a.ts\n@@ -1,2 +1,2 @@\n const s = `\n-hello   world\n+hello world\n";

    assert_eq!(verdicts(diff)?, ["-hello   world +hello world"]);

    Ok(())
}

#[test]
fn a_comment_mark_inside_a_string_opens_no_comment() -> Result<(), DiffError> {
    let diff = "diff --git a/a.ts b/a.ts\n--- a/a.ts\n+++ b/a.ts\n@@ -1,3 +1,3 @@\n const g = \"src/*.ts\";\n const t = base\n-  * rate;\n+  * fee;\n@@ -9,1 +9,1 @@\n-'open\n+'shut\n";

    assert_eq!(
        verdicts(diff)?.first().map(String::as_str),
        Some("-* rate; +* fee;")
    );

    Ok(())
}

#[test]
fn a_comment_mark_after_a_line_comment_opens_no_comment() -> Result<(), DiffError> {
    let diff = "diff --git a/a.ts b/a.ts\n--- a/a.ts\n+++ b/a.ts\n@@ -1,2 +1,2 @@\n f(); // see src/*\n-  * rate;\n+  * fee;\n";

    assert_eq!(verdicts(diff)?, ["-* rate; +* fee;"]);

    Ok(())
}

#[test]
fn a_context_line_keeps_the_removed_string_it_shares_a_number_with() -> Result<(), DiffError> {
    let diff = "diff --git a/a.ts b/a.ts\n--- a/a.ts\n+++ b/a.ts\n@@ -1,5 +1,3 @@\n-call(a,\n-`q\n-r`,\n-b);\n+call(a, `q\n+r`, b);\n tail();\n";

    assert_eq!(verdicts(diff)?, ["format"]);

    Ok(())
}

#[test]
fn a_whole_file_is_hidden_only_on_proof() -> Result<(), DiffError> {
    let header = |first: &str| {
        format!(
            "diff --git a/a.ts b/a.ts\n--- a/a.ts\n+++ b/a.ts\n@@ -1,2 +1,2 @@\n {first}\n-a();\n+b();\n"
        )
    };
    let added = |path: &str| {
        format!(
            "diff --git a/{path} b/{path}\nnew file mode 100644\n--- /dev/null\n+++ b/{path}\n@@ -0,0 +1 @@\n+a();\n"
        )
    };
    let cases = [
        (header("// ids are generated by the server"), None),
        (header("const banner = \"DO NOT EDIT\";"), None),
        (header("// @generated by tool"), Some(Noise::Generated)),
        (
            header("// This file was automatically generated by SWIG."),
            Some(Noise::Generated),
        ),
        (added("a.pb.go"), Some(Noise::Generated)),
        (added("a.generated.ts"), Some(Noise::Generated)),
        (added("a.min.css"), Some(Noise::Generated)),
        (added("a.generated"), None),
        (
            header("// Code generated by protoc-gen-go. DO NOT EDIT."),
            Some(Noise::Generated),
        ),
        (
            header(" * This file is auto-generated."),
            Some(Noise::Generated),
        ),
        (header("// <auto-generated>"), Some(Noise::Generated)),
        (header("# Generated by Django 4.2"), Some(Noise::Generated)),
        (added("openapi/spec/api.ts"), None),
        (added("docs/specs/api.ts"), None),
        (added("spec/models/user_spec.rb"), Some(Noise::Tests)),
        (added("src/tests/api.ts"), Some(Noise::Tests)),
        (added("src/api.spec.ts"), Some(Noise::Tests)),
    ];

    for (diff, want) in cases {
        let files = analyze(&parse_diff(&diff)?, &options())?;

        assert_eq!(files.first().and_then(|file| file.noise), want, "{diff}");
    }

    Ok(())
}

#[test]
fn a_quoted_path_is_read_unquoted() -> Result<(), DiffError> {
    let diff = "diff --git \"a/caf\\303\\251 \\\"x\\\".ts\" \"b/caf\\303\\251 \\\"x\\\".ts\"\n--- \"a/caf\\303\\251 \\\"x\\\".ts\"\n+++ \"b/caf\\303\\251 \\\"x\\\".ts\"\n@@ -1 +1 @@\n-a\n+b\n";
    let files = parse_diff(diff)?;
    let paths: Vec<(&str, &str)> = files
        .iter()
        .map(|file| (file.old_path.as_str(), file.path.as_str()))
        .collect();

    assert_eq!(paths, [("café \"x\".ts", "café \"x\".ts")]);

    Ok(())
}

#[test]
fn a_generated_glob_takes_nested_braces() -> Result<(), DiffError> {
    let options = FocusOptions {
        generated: vec!["gen/{a,{b,c}}.ts".to_owned()],
        ..options()
    };
    let files = analyze(
        &parse_diff(&modified("gen/c.ts", &[(&["a"], &["b"])]))?,
        &options,
    )?;

    assert_eq!(
        files.first().and_then(|file| file.noise),
        Some(Noise::Generated)
    );

    Ok(())
}

#[test]
fn judges_each_block_from_its_tokens() -> Result<(), DiffError> {
    for case in CASES {
        assert_eq!(
            verdicts(&modified(case.path, case.edits))?,
            case.want,
            "{}",
            case.name
        );
    }

    Ok(())
}

#[test]
fn a_schema_line_mirrors_a_setting_changed_in_code() -> Result<(), DiffError> {
    let diff = modified("config.example.json", &[(&[], &["  \"maxRetries\": 2,"])])
        + &modified("src/config.ts", &[(&[], &["const maxRetries = 2;"])]);
    let files = analyze(&parse_diff(&diff)?, &options())?;
    let noise: Vec<Option<Noise>> = files
        .iter()
        .flat_map(changes)
        .map(|change| change.noise)
        .collect();

    assert_eq!(noise, [Some(Noise::Mirrors), None]);

    Ok(())
}

#[test]
fn code_commented_out_around_its_context_stays() -> Result<(), DiffError> {
    let diff =
        "diff --git a/a.ts b/a.ts\n--- a/a.ts\n+++ b/a.ts\n@@ -1,1 +1,3 @@\n+/*\n guard();\n+*/\n";

    assert_eq!(verdicts(diff)?, ["+/*", "+*/"]);

    Ok(())
}

#[test]
fn a_registered_language_needs_only_its_data() -> Result<(), DiffError> {
    static LINES: LineRules = LineRules {
        comment: &["--"],
        ..LineRules::PLAIN
    };
    const MADE_UP: &[Language] = &[Language {
        extensions: &["zz"],
        lines: &LINES,
        syntax: Syntax {
            line_comment: &["--"],
            ..Syntax::PLAIN
        },
    }];
    let diff = modified("a.zz", &[(&["-- old words"], &["-- new words"])]);
    let registered = FocusOptions {
        languages: Languages::new(&[MADE_UP]),
        ..FocusOptions::default()
    };
    let noise = |options: &FocusOptions| -> Result<Vec<Option<Noise>>, DiffError> {
        Ok(analyze(&parse_diff(&diff)?, options)?
            .iter()
            .flat_map(changes)
            .map(|change| change.noise)
            .collect())
    };

    assert_eq!(noise(&registered)?, vec![Some(Noise::Comments)]);
    assert_eq!(noise(&FocusOptions::default())?, vec![None]);
    Ok(())
}
