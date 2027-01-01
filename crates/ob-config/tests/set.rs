use ob_config::{parse_config_value, set_yaml_value, unknown_key_problem};
use pretty_assertions::assert_eq;
use rstest::rstest;
use serde_json::{Value, json};

const FILE: &str = "# root config\nversion: 1\n\ndefaults:\n  # the editor every repo opens in\n  ide: vscode   # change me\n  commands:\n    test: bun test\n\nrepos:\n  web:\n    ide: webstorm\n# trailing note\n";

fn problem(key: &str) -> Option<String> {
    let path: Vec<&str> = key.split('.').collect();

    unknown_key_problem(&path)
}

#[rstest]
#[case("schedules.time-zone")]
#[case("schedules.jobs.nightly.cron")]
#[case("defaults.ide")]
#[case("defaults.ide.name")]
#[case("defaults.ide.github")]
#[case("defaults.commands.test")]
#[case("defaults.hooks.post-add")]
#[case("defaults.check-queue.max-parallel")]
#[case("repos.web.ide")]
#[case("owners.DavidDudson.review.ship-pr")]
#[case("defaults.x-acme.squad.name")]
#[case("defaults.project-management.branch-types.Bug")]
#[case("guard.read-paths")]
#[case("github-orgs")]
#[case("version")]
#[case("stack.style")]
#[case("stack.thresholds.max-lines")]
#[case("repos.web.stack.max-depth")]
#[case("owners.DavidDudson.stack.style")]
#[case("release.start")]
#[case("repos.web.release.stale-after")]
fn the_schema_knows(#[case] key: &str) {
    assert_eq!(problem(key), None);
}

#[rstest]
#[case("defualts.ide", "unknown key 'defualts' (did you mean 'defaults'?)")]
#[case(
    "defaults.idee",
    "unknown key 'idee' under defaults (did you mean 'ide'?)"
)]
#[case(
    "defaults.review.ship-pr.name",
    "unknown key 'name' under defaults.review.ship-pr"
)]
fn the_schema_refuses(#[case] key: &str, #[case] want: &str) {
    assert_eq!(problem(key).as_deref(), Some(want));
}

#[rstest]
#[case("x-acme.squad", "unknown key 'x-acme'")]
#[case("defaults.stack.style", "unknown key 'stack' under defaults")]
#[case("repos.web.mux", "unknown key 'mux' under repos.web")]
#[case("guard.allow", "unknown key 'allow' under guard")]
fn the_schema_refuses_with_a_prefix(#[case] key: &str, #[case] prefix: &str) {
    assert!(problem(key).is_some_and(|text| text.starts_with(prefix)));
}

#[rstest]
#[case("zed", json!("zed"))]
#[case("5", json!(5))]
#[case("true", json!(true))]
#[case("[a, b]", json!(["a", "b"]))]
#[case("{ test: bun test }", json!({ "test": "bun test" }))]
#[case("nix develop --command", json!("nix develop --command"))]
#[case("", json!(""))]
#[case("a: b: c", json!("a: b: c"))]
#[case("bun test # fast", json!("bun test # fast"))]
#[case("echo a: b", json!("echo a: b"))]
#[case("- x", json!("- x"))]
#[case("1.10", json!("1.10"))]
#[case("null", json!(null))]
#[case("yes", json!("yes"))]
#[case("~", json!("~"))]
#[case("Null", json!("Null"))]
#[case("[a, b", json!("[a, b"))]
#[case("false", json!(false))]
#[case("-5", json!(-5))]
#[case("1e3", json!("1e3"))]
#[case("\"5\"", json!("5"))]
#[case("'true'", json!("true"))]
#[case("\"a\" \"b\"", json!("\"a\" \"b\""))]
fn a_command_line_value_keeps_the_type_it_was_written_with(
    #[case] text: &str,
    #[case] want: Value,
) {
    assert_eq!(parse_config_value(text), want);
}

#[rstest]
#[case::replace(
    FILE,
    &["defaults", "ide"],
    json!("zed"),
    "# root config\nversion: 1\n\ndefaults:\n  # the editor every repo opens in\n  ide: zed   # change me\n  commands:\n    test: bun test\n\nrepos:\n  web:\n    ide: webstorm\n# trailing note\n"
)]
#[case::add_at_the_end_of_the_mapping(
    FILE,
    &["defaults", "commands", "lint"],
    json!("oxlint"),
    "# root config\nversion: 1\n\ndefaults:\n  # the editor every repo opens in\n  ide: vscode   # change me\n  commands:\n    test: bun test\n    lint: oxlint\n\nrepos:\n  web:\n    ide: webstorm\n# trailing note\n"
)]
#[case::add_the_mappings_on_the_way(
    FILE,
    &["repos", "api", "check-queue", "max-parallel"],
    json!(2),
    "# root config\nversion: 1\n\ndefaults:\n  # the editor every repo opens in\n  ide: vscode   # change me\n  commands:\n    test: bun test\n\nrepos:\n  web:\n    ide: webstorm\n  api:\n    check-queue:\n      max-parallel: 2\n# trailing note\n"
)]
#[case::top_level_before_trailing_comments(
    FILE,
    &["github-orgs"],
    json!(["acme"]),
    "# root config\nversion: 1\n\ndefaults:\n  # the editor every repo opens in\n  ide: vscode   # change me\n  commands:\n    test: bun test\n\nrepos:\n  web:\n    ide: webstorm\ngithub-orgs: [\"acme\"]\n# trailing note\n"
)]
#[case::block_to_scalar(
    FILE,
    &["defaults", "commands"],
    json!({ "lint": "x" }),
    "# root config\nversion: 1\n\ndefaults:\n  # the editor every repo opens in\n  ide: vscode   # change me\n  commands: {\"lint\":\"x\"}\n\nrepos:\n  web:\n    ide: webstorm\n# trailing note\n"
)]
#[case::into_a_null_mapping(
    "defaults:\nrepos: ~ # none yet\n",
    &["repos", "web", "ide"],
    json!("zed"),
    "defaults:\nrepos: # none yet\n  web:\n    ide: zed\n"
)]
#[case::comment_after_a_quote_in_a_plain_value(
    "commands:\n  test: echo don't # keep\n",
    &["commands", "test"],
    json!("t"),
    "commands:\n  test: t # keep\n"
)]
#[case::comment_after_a_quoted_hash(
    "ide: \"a # b\" # keep\n",
    &["ide"],
    json!("zed"),
    "ide: zed # keep\n"
)]
#[case::comment_after_a_single_quoted_hash(
    "ide: 'it''s # x' # keep\n",
    &["ide"],
    json!("zed"),
    "ide: zed # keep\n"
)]
#[case::comment_after_a_flow_list(
    "orgs: [\"a # b\", c] # keep\n",
    &["orgs"],
    json!(["d"]),
    "orgs: [\"d\"] # keep\n"
)]
#[case::a_string_yaml_would_retype_is_quoted(
    "ide: vscode\n",
    &["ide"],
    json!("true"),
    "ide: \"true\"\n"
)]
#[case::a_string_with_a_comment_mark_is_quoted(
    "ide: vscode\n",
    &["ide"],
    json!("a # b"),
    "ide: \"a # b\"\n"
)]
#[case::a_number_stays_a_number("ide: vscode\n", &["ide"], json!(5), "ide: 5\n")]
#[case::a_list_is_flow("ide: vscode\n", &["ide"], json!(["a", "b"]), "ide: [\"a\",\"b\"]\n")]
#[case::empty_file("", &["defaults", "ide"], json!("zed"), "defaults:\n  ide: zed\n")]
#[case::follows_the_indent(
    "defaults:\n    ide: zed\n",
    &["defaults", "commands", "test"],
    json!("t"),
    "defaults:\n    ide: zed\n    commands:\n        test: t\n"
)]
#[case::quoted_key_matches(
    "repos:\n  \"web\": {}\n",
    &["repos", "web", "ide"],
    json!("zed"),
    "repos:\n  \"web\":\n    ide: zed\n"
)]
#[case::key_yaml_would_misread(
    "repos:\n",
    &["repos", "true", "ide"],
    json!("zed"),
    "repos:\n  \"true\":\n    ide: zed\n"
)]
#[case::document_start_marker(
    "---\ndefaults:\n  ide: vscode\n",
    &["defaults", "ide"],
    json!("zed"),
    "---\ndefaults:\n  ide: zed\n"
)]
#[case::past_an_indentless_list(
    "skill-extensions:\n- a\ndefaults:\n  ide: vscode\n",
    &["defaults", "ide"],
    json!("zed"),
    "skill-extensions:\n- a\ndefaults:\n  ide: zed\n"
)]
#[case::after_a_nested_indentless_list(
    "defaults:\n  mcp-servers:\n  - a\n",
    &["defaults", "ide"],
    json!("zed"),
    "defaults:\n  mcp-servers:\n  - a\n  ide: zed\n"
)]
#[case::below_the_comments_of_a_file_with_no_keys(
    "# managed by me\n",
    &["defaults", "ide"],
    json!("zed"),
    "# managed by me\ndefaults:\n  ide: zed\n"
)]
#[case::sibling_keys_with_a_colon(
    "defaults:\n  commands:\n    test:unit: bun test unit\n    build: x\n",
    &["defaults", "commands", "build"],
    json!("y"),
    "defaults:\n  commands:\n    test:unit: bun test unit\n    build: y\n"
)]
#[case::replace_a_key_with_a_colon(
    "commands:\n  test:unit: a # keep\n",
    &["commands", "test:unit"],
    json!("b"),
    "commands:\n  test:unit: b # keep\n"
)]
#[case::add_beside_a_key_with_a_hash(
    "repos:\n  owner/repo#42:\n    ide: zed\n",
    &["repos", "web", "ide"],
    json!("zed"),
    "repos:\n  owner/repo#42:\n    ide: zed\n  web:\n    ide: zed\n"
)]
#[case::beside_a_multi_line_value(
    "a: |\n  b: not a key\nc:\n  d: one\n    two\n  e: 1\n",
    &["c", "e"],
    json!(2),
    "a: |\n  b: not a key\nc:\n  d: one\n    two\n  e: 2\n"
)]
#[case::after_a_key_with_wide_characters(
    "é:x: 1 # ü\n",
    &["é:x"],
    json!(2),
    "é:x: 2 # ü\n"
)]
fn the_edit_changes_one_value_and_nothing_else(
    #[case] text: &str,
    #[case] path: &[&str],
    #[case] value: Value,
    #[case] want: &str,
) {
    assert_eq!(
        set_yaml_value(text, path, &value).map_err(|error| error.to_string()),
        Ok(want.to_owned())
    );
}

#[rstest]
#[case::flow_mapping("defaults: { ide: vscode }\n", &["defaults", "ide"], "defaults is written inline")]
#[case::crlf("defaults:\r\n  ide: vscode\r\n", &["defaults", "ide"], "CRLF")]
#[case::list("defaults:\n  - a\n", &["defaults", "ide"], "defaults is a list, not a block mapping")]
#[case::two_documents("a: 1\n---\nb: 2\n", &["a"], "more than one YAML document")]
#[case::dropped_anchor(
    "defaults:\n  ide: &e vscode\nrepos:\n  web:\n    ide: *e\n",
    &["defaults", "ide"],
    "without changing other keys"
)]
#[case::empty_segment("", &["defaults", ""], "is not a key")]
fn the_edit_refuses(#[case] text: &str, #[case] path: &[&str], #[case] reason: &str) {
    let got = set_yaml_value(text, path, &json!("zed"))
        .err()
        .map_or_default(|error| error.to_string());

    assert!(got.contains(reason), "{got}");
}
