//! The verdicts that need to know what a word is, from the diff text alone.

use ob_diff::{DiffError, FocusOptions, Noise, analyze, changes, parse_diff};
use pretty_assertions::assert_eq;

/// Removed and added lines of one change block.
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
    let files = analyze(&parse_diff(diff)?, &FocusOptions::default())?;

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
    let files = analyze(&parse_diff(&diff)?, &FocusOptions::default())?;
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
