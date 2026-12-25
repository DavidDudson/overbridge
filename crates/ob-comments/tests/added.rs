//! What a unified diff adds as comments, by comment family, and which paths count as docs.

use ob_comments::{added_comments, is_agent_file, is_docs_path, is_generated_path, prose_kind};

fn patch(lines: &[&str]) -> String {
    let body: Vec<String> = lines.iter().map(|line| format!("+{line}")).collect();

    format!(
        "@@ -1,2 +1,{} @@\n keep\n{}\n tail\n",
        lines.len().saturating_add(2),
        body.join("\n")
    )
}

fn texts(path: &str, diff: &str) -> Vec<String> {
    added_comments(path, diff)
        .comments
        .into_iter()
        .map(|comment| comment.text)
        .collect()
}

fn count(path: &str, diff: &str) -> usize {
    added_comments(path, diff).comments.len()
}

#[test]
fn slash_family_takes_line_block_and_doc_comments() {
    let diff = patch(&[
        "// note",
        "const x = 1;",
        "/** doc */",
        "/*",
        " * open",
        " */",
    ]);

    assert_eq!(
        texts("src/a.ts", &diff),
        ["// note", "/** doc */", "/*", "* open", "*/"]
    );
    assert!(!added_comments("src/a.ts", &diff).docs);
}

#[test]
fn each_family_finds_its_own_marker() {
    assert_eq!(count("a.py", &patch(&["# why", "x = 1"])), 1);
    assert_eq!(count("ci.yml", &patch(&["# why", "a: 1"])), 1);
    assert_eq!(count("a.html", &patch(&["<!-- one -->", "<p>x</p>"])), 1);
    assert_eq!(
        count("a.html", &patch(&["<!-- open", "still", "-->", "<p>x</p>"])),
        3
    );
    assert_eq!(count("q.sql", &patch(&["-- why", "select 1;"])), 1);
}

#[test]
fn code_and_removed_or_context_lines_are_not_comments() {
    assert_eq!(count("a.ts", &patch(&["const x = 1;"])), 0);
    assert_eq!(count("a.ts", "@@ -1,2 +1,1 @@\n-// gone\n // context\n"), 0);
}

#[test]
fn a_comment_carries_the_line_it_was_added_on() {
    let found = added_comments("a.ts", &patch(&["// x"])).comments;

    assert_eq!(found.first().map(|comment| comment.line), Some(2));
}

#[test]
fn shebangs_and_pragmas_are_not_comments() {
    assert_eq!(count("a.sh", "@@ -0,0 +1,2 @@\n+#!/bin/sh\n+echo hi\n"), 0);
    assert_eq!(
        count(
            "a.ts",
            &patch(&["// @ts-expect-error", "// eslint-disable-next-line"])
        ),
        0
    );
}

#[test]
fn pragmas_match_exactly_so_prose_with_the_same_first_word_is_a_comment() {
    assert_eq!(
        texts(
            "a.py",
            &patch(&["# types must match the schema", "# type: ignore"])
        ),
        ["# types must match the schema"]
    );
    assert_eq!(
        texts(
            "a.ts",
            &patch(&[
                "// eslint is slow here",
                "// eslint-disable-next-line no-undef",
                "/* eslint-env node */",
            ])
        ),
        ["// eslint is slow here"]
    );
}

#[test]
fn generated_paths_and_markers_are_exempt() {
    assert_eq!(count("pnpm-lock.yaml", &patch(&["# x"])), 0);
    assert_eq!(
        count("src/gen.ts", "@@ -0,0 +1,2 @@\n+// @generated\n+// more\n"),
        0
    );
}

#[test]
fn a_licence_header_is_exempt_but_code_near_the_top_never_silences_the_edit() {
    assert_eq!(
        count(
            "a.ts",
            "@@ -0,0 +1,3 @@\n+// SPDX-License-Identifier: MIT\n+// Copyright 2026\n+export {};\n"
        ),
        0
    );
    let header = "@@ -0,0 +1,6 @@\n+/*\n+ * Licensed under the MIT licence.\n+ * Permission is hereby granted.\n+ */\n+// explains why\n+handle(c);\n";

    assert_eq!(texts("a.ts", header), ["// explains why"]);
    assert_eq!(count("a.ts", "@@ -0,0 +1,2 @@\n+// note\n+handle(c);\n"), 1);
    assert!(!added_comments("a.ts", "@@ -0,0 +1,2 @@\n+// note\n+x(c);\n").docs);
}

#[test]
fn a_licence_mention_outside_the_header_is_a_comment() {
    assert_eq!(
        count(
            "a.ts",
            "@@ -40,1 +40,2 @@\n keep\n+// Copyright handling is per-region\n"
        ),
        1
    );
}

#[test]
fn a_comment_after_code_counts_but_a_marker_inside_a_string_or_url_does_not() {
    assert_eq!(
        texts(
            "a.ts",
            &patch(&[
                "let n = 0; // retry count",
                "const u = 'http://x.test';",
                "const s = \"a // b\";",
                "run(a, /* why */ b);",
            ])
        ),
        ["let n = 0; // retry count", "run(a, /* why */ b);"]
    );
    assert_eq!(
        count(
            "a.py",
            &patch(&["x = 1  # why", "y = \"#tag\"", "z = ${#a}"])
        ),
        1
    );
    assert_eq!(
        count("a.sh", &patch(&["echo \"a # b\"", "n=${#arr[@]}"])),
        0
    );
}

#[test]
fn a_trailing_block_comment_that_stays_open_carries_to_the_next_lines() {
    assert_eq!(
        count(
            "a.ts",
            &patch(&["run(); /* open", "still", "*/", "done();"])
        ),
        3
    );
}

#[test]
fn an_unknown_extension_has_no_comment_family() {
    assert_eq!(count("a.xyz", &patch(&["// x"])), 0);
}

#[test]
fn readme_and_docs_edits_are_flagged_as_docs_not_as_comments() {
    let found = added_comments("README.md", &patch(&["<!-- hidden -->", "text"]));

    assert!(found.docs);
    assert_eq!(found.comments.len(), 0);
    assert!(is_docs_path("docs/a/b.txt"));
    assert!(!is_docs_path("src/readme-parser.ts"));
    assert!(!is_docs_path("plugin/skills/x/SKILL.md"));
}

#[test]
fn code_in_a_docs_or_agent_folder_is_code_not_prose() {
    let table = [
        ("docs/guide.md", Some("docs")),
        (".claude/rules/a.md", Some("agent-files")),
        ("README.md", Some("readmes")),
        ("src/doc/render.rs", None),
        (".claude/hooks/x.sh", None),
        ("docs/site/page.tsx", None),
    ];

    for (path, want) in table {
        assert_eq!(prose_kind(path), want, "{path}");
    }
    assert_eq!(count("src/doc/render.rs", &patch(&["// x"])), 1);
}

#[test]
fn an_added_marker_does_not_exempt_an_existing_file() {
    let diff = "@@ -1,2 +1,4 @@\n keep\n+// ids are autogenerated\n+const x = 1; // why\n tail\n";

    assert_eq!(count("a.ts", diff), 2);
}

#[test]
fn a_context_line_that_only_mentions_generation_exempts_nothing() {
    for mention in [
        "// ids are autogenerated",
        "// DO NOT EDIT below this line by hand",
        "// the code generated by the macro is checked here",
    ] {
        let diff = format!("@@ -1,2 +1,3 @@\n {mention}\n keep\n+// why\n");

        assert_eq!(count("a.ts", &diff), 1, "{mention}");
    }
}

#[test]
fn a_generated_header_the_file_already_had_exempts() {
    for header in [
        "// Code generated by protoc-gen-go. DO NOT EDIT.",
        "/* This file is auto-generated, do not modify */",
        "# This file is automatically @generated by Cargo.",
        "// AUTO-GENERATED FILE. DO NOT EDIT.",
    ] {
        let diff = format!("@@ -1,2 +1,3 @@\n {header}\n keep\n+// why\n");

        assert_eq!(count("a.ts", &diff), 0, "{header}");
    }
}

#[test]
fn a_marker_the_file_already_had_or_a_new_file_exempts() {
    for diff in [
        "@@ -1,2 +1,3 @@\n // @generated\n keep\n+// why\n",
        "@@ -1,2 +1,2 @@\n-// @generated at 1\n+// @generated at 2\n keep\n",
        "@@ -0,0 +1,2 @@\n+// @generated\n+// why\n",
    ] {
        assert_eq!(count("a.ts", diff), 0, "{diff}");
    }
}

#[test]
fn a_removed_marker_exempts_only_when_a_new_one_replaces_it() {
    let dropped = "@@ -1,2 +1,2 @@\n-// @generated\n+// hand note\n keep\n";
    let replaced = "@@ -1,2 +1,2 @@\n--- @generated at 1\n+-- @generated at 2\n keep\n";

    assert_eq!(count("a.ts", dropped), 1);
    assert_eq!(count("a.sql", replaced), 0);
}

#[test]
fn path_kinds_match_whole_names_and_folders_only() {
    type Check = fn(&str) -> bool;
    let table: [(Check, &str, bool); 30] = [
        (is_agent_file, "claude.md", true),
        (is_agent_file, "a/AGENTS.md", true),
        (is_agent_file, "a/myagents.md", false),
        (is_agent_file, "a/.cursor/x", true),
        (is_agent_file, "a/.cursor", false),
        (is_agent_file, ".cursorrules", true),
        (is_agent_file, ".github/copilot-instructions.md", true),
        (is_agent_file, ".github/instructions/a.txt", true),
        (is_agent_file, ".github/instructions", false),
        (is_agent_file, "x/skills/a/b/c.MD", true),
        (is_agent_file, "skills/a.md", false),
        (is_agent_file, "skills/a/.md", false),
        (is_docs_path, "Doc/a", true),
        (is_docs_path, "a/docs", false),
        (is_docs_path, "mydocs/a", false),
        (is_docs_path, "a/changelog", true),
        (is_docs_path, "a/README.zh_CN", true),
        (is_docs_path, "a/readme.tar.gz", false),
        (is_docs_path, "a/readme.", false),
        (is_generated_path, "node_modules/a.js", true),
        (is_generated_path, "a/__generated__/b.ts", true),
        (is_generated_path, "a/dist", false),
        (is_generated_path, "a/Dist/b", false),
        (is_generated_path, "a.min.js", true),
        (is_generated_path, "a.generated.ts", true),
        (is_generated_path, "a.generated.d.ts", false),
        (is_generated_path, "a.generated.", false),
        (is_generated_path, "a/bun.lockb", true),
        (is_generated_path, "a/package-lock.json", true),
        (is_generated_path, "a/my-pnpm-lock.yaml", false),
    ];

    for (check, path, want) in table {
        assert_eq!(check(path), want, "{path}");
    }
}
#[test]
fn generated_and_agent_paths_are_told_apart() {
    let cases = [
        ("a/node_modules/b.js", true, false),
        ("dist/a.js", true, false),
        ("yarn.lock", true, false),
        ("a.min.js", true, false),
        ("a.generated.ts", true, false),
        ("a.generated", false, false),
        ("dist", false, false),
        ("CLAUDE.md", false, true),
        ("a/agents.MD", false, true),
        (".claude/x/y", false, true),
        (".github/instructions/a", false, true),
        ("plugin/skills/x/SKILL.md", false, true),
        ("skills/SKILL.md", false, false),
        ("docs/claude.txt", false, false),
    ];

    for (path, generated, agent) in cases {
        assert_eq!(is_generated_path(path), generated, "{path}");
        assert_eq!(is_agent_file(path), agent, "{path}");
    }
}
