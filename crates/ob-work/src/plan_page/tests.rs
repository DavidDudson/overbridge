use std::path::PathBuf;

use ob_cli::Env;
use rstest::rstest;

use super::execute;
use crate::pr_target::Refusal;

const PNG: &[u8] = b"\x89PNG\r\n\x1a\nrest";

fn world(manifest: &str) -> (tempfile::TempDir, Env) {
    let dir = tempfile::tempdir().expect("tempdir");
    let root: PathBuf = dir.path().canonicalize().expect("root");
    let app = root.join("w/app");

    std::fs::create_dir_all(&app).expect("worktree");
    std::fs::write(app.join("plan.json"), manifest).expect("manifest");
    std::fs::write(app.join("mock.png"), PNG).expect("mock");
    std::fs::write(app.join("flow.svg"), "<svg/>").expect("diagram");
    std::fs::write(root.join("outside.png"), PNG).expect("outside");
    let env = Env {
        cwd: app,
        name: Some("w".to_owned()),
        root,
        vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
    };

    (dir, env)
}

fn plan(extra: &str) -> String {
    format!(
        r#"{{"title":"Saved filters","goal":"Users keep a filter","architecture":"One store owns filters","pattern":"Repository, as in SavedSearch","steps":["Add the store"],{extra}}}"#
    )
}

fn refusal(manifest: &str) -> String {
    let (_dir, env) = world(manifest);
    let Err(Refusal(why)) = execute(&env, "w", &["plan.json", "--check"]) else {
        return String::new();
    };

    why
}

#[rstest]
#[case::no_design(r#""touches":["ui"]"#, "touches ui and has no design")]
#[case::design_without_a_target(
    r#""touches":["ui"],"designs":[{"title":"List"}]"#,
    "needs an https `url` or an `image`"
)]
#[case::script_link_beside_a_picture(
    r#""touches":["ui"],"designs":[{"title":"List","image":"mock.png","url":"javascript:alert(1)"}]"#,
    "any `url` must be https"
)]
#[case::picture_that_is_not_one(
    r#""touches":[],"diagram":"plan.json""#,
    "is not a PNG, JPEG, GIF, WebP or SVG picture"
)]
#[case::no_contract(r#""touches":["api"]"#, "no example request and response")]
#[case::half_a_contract(
    r#""touches":["api"],"contracts":[{"kind":"api","title":"Save","request":"{}"}]"#,
    "contract 'Save' needs"
)]
#[case::no_schema(r#""touches":["db"]"#, "no example schema")]
#[case::no_metric(r#""touches":["perf"]"#, "no baseline metric")]
#[case::two_runs(
    r#""touches":["perf"],"metrics":[{"name":"load","unit":"ms","better":"lower","setup":"10k rows","baseline":[9,9],"target":5}]"#,
    "at least 3 `baseline` runs"
)]
#[case::open_question(r#""touches":[],"open_questions":["Per user?"]"#, "1 open question(s)")]
#[case::picture_outside(
    r#""touches":["ui"],"designs":[{"title":"List","image":"../../outside.png"}]"#,
    "must be inside this workspace's folder"
)]
#[case::undeclared_surfaces(r#""assumptions":[]"#, "missing field `touches`")]
fn refuses_a_plan_that_is_not_ready(#[case] extra: &str, #[case] why: &str) {
    let said = refusal(&plan(extra));

    assert!(said.contains(why), "{said}");
}

#[test]
fn refuses_an_essence_too_long_to_read() {
    let manifest = plan(r#""touches":[]"#).replace("Users keep a filter", &"g".repeat(201));

    assert!(refusal(&manifest).contains("`goal` is 201 characters, over 200"));
}

#[test]
fn renders_the_essence_the_design_and_the_baseline() {
    let extra = r#""diagram":"flow.svg","touches":["ui","api","perf"],"designs":[{"title":"<List>","image":"mock.png","url":"https://claude.ai/d/1"}],"contracts":[{"kind":"api","title":"Save","request":"POST /filters","response":"201"}],"metrics":[{"name":"load","unit":"ms","better":"lower","setup":"10k rows","baseline":[930,900,910],"target":500}]"#;
    let (_dir, env) = world(&plan(extra));

    let said = execute(&env, "w", &["plan.json"]).map_err(|Refusal(why)| why);

    assert!(said.expect("rendered").starts_with("wrote "));
    let page = std::fs::read_to_string(env.cwd.join("plan.html")).expect("page");
    for shown in [
        "One store owns filters",
        "data:image/svg+xml;base64,PHN2Zy8+",
        "data:image/png;base64,",
        "&lt;List&gt;",
        "POST /filters",
        "<td>910 ms</td><td>500 ms</td>",
    ] {
        assert!(page.contains(shown), "{shown} is not in {page}");
    }
}

#[test]
fn accepts_an_svg_with_a_prolog() {
    let (_dir, env) = world(&plan(r#""touches":[],"diagram":"flow.svg""#));
    std::fs::write(
        env.cwd.join("flow.svg"),
        "\u{feff}<?xml version=\"1.0\"?>\n<!-- dot -->\n<!DOCTYPE svg>\n<svg/>",
    )
    .expect("diagram");

    let said = execute(&env, "w", &["plan.json", "--check"]).map_err(|Refusal(why)| why);

    assert_eq!(said, Ok("plan ready, no gaps".to_owned()));
}

#[test]
fn never_writes_the_page_through_a_link() {
    let (dir, env) = world(&plan(r#""touches":[]"#));
    let victim = dir.path().join("outside.png");
    std::os::unix::fs::symlink(&victim, env.cwd.join("plan.html")).expect("link");

    let said = execute(&env, "w", &["plan.json"]).map_err(|Refusal(why)| why);

    assert!(said.expect_err("refused").contains("plain file"));
    assert_eq!(std::fs::read(victim).expect("victim"), PNG);
}

#[test]
fn check_writes_nothing() {
    let (_dir, env) = world(&plan(r#""touches":[]"#));

    let said = execute(&env, "w", &["plan.json", "--check"]).map_err(|Refusal(why)| why);

    assert_eq!(said, Ok("plan ready, no gaps".to_owned()));
    assert!(!env.cwd.join("plan.html").exists());
}
