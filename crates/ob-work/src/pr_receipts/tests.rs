use ob_proto::state_view::StateError;
use rstest::rstest;
use std::cell::RefCell;

use super::manifest::{Metric, Receipt};
use super::*;
use crate::pr_thread::Held;

const PNG: &[u8] = b"\x89PNG\r\n\x1a\nrest";

/// A `gh` that uploads: it answers each step and keeps the calls.
#[derive(Default)]
struct Fake {
    calls: RefCell<Vec<String>>,
}

impl Host for Fake {
    fn gh(&self, args: &[&str]) -> GhOut {
        self.calls.borrow_mut().push(args.join(" "));
        let stdout = match args {
            ["pr-artifact", "list", ..] => {
                r#"[{"name":"receipts","number":3},{"name":"receipts-interactive","number":4}]"#
            }
            ["pr-artifact", "view", _, "4", ..] => {
                r#"{"body":"<!doctype html>","url":"https://github.test/art/4"}"#
            }
            ["pr-artifact", "view", ..] => {
                r#"{"body":"<!-- receipts-inline:start -->\nshown\n<!-- receipts-inline:end -->\nmore","url":"https://github.test/art/3"}"#
            }
            ["api", _, "--jq", ..] => "intro\n<!-- receipts -->\n",
            _ => "",
        };

        GhOut {
            ok: true,
            code: Some(0),
            stdout: stdout.to_owned(),
            stderr: String::new(),
        }
    }

    fn held(&self, _ws: &str) -> Result<Vec<Held>, Refusal> {
        Ok(vec![Held {
            slug: "acme/app".to_owned(),
            prs: BTreeSet::from([7]),
            branches: BTreeSet::new(),
        }])
    }

    fn is_review(&self, _ws: &str) -> Result<bool, StateError> {
        Ok(false)
    }

    fn refresh(&self, _slug: &str, _pr: u64) -> String {
        "refreshed".to_owned()
    }
}

fn world(config: &str, manifest: &str) -> (tempfile::TempDir, Env) {
    let dir = tempfile::tempdir().expect("tempdir");
    let root: PathBuf = dir.path().canonicalize().expect("root");
    let app = root.join("w/app");

    std::fs::create_dir_all(&app).expect("worktree");
    std::fs::create_dir_all(root.join(".overbridge")).expect("meta");
    std::fs::write(
        root.join("repos.toml"),
        "[repos.app]\nurl = \"git@github.com:acme/app.git\"\n",
    )
    .expect("repos");
    std::fs::write(
        root.join(".overbridge/state.json"),
        r#"{"workspaces":{"w":{"repos":{"app":{"branch":"b","pr":7}}}}}"#,
    )
    .expect("state");
    std::fs::write(app.join("overbridge.yml"), config).expect("config");
    std::fs::write(app.join("r.json"), manifest).expect("manifest");
    std::fs::write(app.join("a.png"), PNG).expect("after");
    std::fs::write(app.join("b.png"), [PNG, b"before"].concat()).expect("before");
    std::fs::write(app.join("a-copy.png"), PNG).expect("copy");
    std::fs::write(app.join("t.txt"), "same").expect("text");
    std::fs::write(app.join("t-copy.txt"), "same").expect("text copy");
    std::fs::write(app.join("out.txt"), "ghp_0123456789abcdef").expect("secret");
    std::fs::write(root.join("outside.png"), PNG).expect("outside");
    let env = Env {
        cwd: app,
        name: Some("w".to_owned()),
        root,
        vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
    };

    (dir, env)
}

fn call(config: &str, manifest: &str, args: &[&str]) -> (Exit, String, Vec<String>) {
    let (_dir, env) = world(config, manifest);
    let host = Fake::default();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let mut io = Io {
        now_ms: 0,
        out: &mut out,
        err: &mut err,
    };
    let exit = execute(&env, &host, "w", args, &mut io);

    (
        exit,
        String::from_utf8(err).expect("utf8"),
        host.calls.into_inner(),
    )
}

fn one(entry: &str) -> String {
    format!(r#"{{"receipts":[{{"id":"A","title":"Login",{entry}}}]}}"#)
}

#[test]
fn publishes_the_diff_page_and_the_report_then_fills_the_marker() {
    let manifest = one(r#""kind":"screenshot","changed":true,"before":"b.png","after":"a.png""#);
    let (exit, err, calls) = call("pr-artifacts: true\n", &manifest, &["app", "r.json"]);

    assert_eq!(exit, Exit::Code(0), "{err}");
    assert!(calls[0].contains("--name receipts-interactive"));
    assert!(calls[3].starts_with("pr-artifact publish 7 -R acme/app --name receipts --body-file"));
    assert_eq!(calls[3].matches("--attach").count(), 2);
    assert_eq!(
        calls[7],
        "api -X PATCH repos/acme/app/pulls/7 -f body=intro\n<!-- receipts:start -->\nshown\n<!-- receipts:end -->"
    );
}

#[test]
fn the_outcome_record_outlives_the_scratch_files_and_takes_the_published_url() {
    let manifest = one(r#""kind":"screenshot","after":"a.png""#);
    let (_dir, env) = world("pr-artifacts: true\n", &manifest);
    let host = Fake::default();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let mut io = Io {
        now_ms: 5,
        out: &mut out,
        err: &mut err,
    };
    let recorded = || {
        let outcome = ob_fs::outcome::read(&env.meta(), "w").expect("read");

        outcome.expect("record").layers["app@b"].receipts.clone()
    };

    execute(&env, &host, "w", &["app", "r.json", "--check"], &mut io);
    let checked = recorded().expect("receipts");
    let copy = env.meta().join(&checked[0].files[0]);

    assert_eq!(std::fs::read(copy).expect("copy"), PNG);
    assert_eq!(checked[0].url, None);
    execute(&env, &host, "w", &["app", "r.json"], &mut io);
    assert_eq!(
        recorded().expect("receipts")[0].url.as_deref(),
        Some("https://github.test/art/3")
    );
    assert_eq!(recorded().expect("receipts")[0].files.len(), 1);
}

#[rstest]
#[case::planned(r#""kind":"screenshot""#, "has no `after` file")]
#[case::no_before(
    r#""kind":"screenshot","changed":true,"after":"a.png""#,
    "no `before` file"
)]
#[case::few_runs(
    r#""kind":"perf","setup":"s","metrics":[{"name":"load","unit":"ms","better":"lower","before":[9,9],"after":[1,1]}]"#,
    "at least 3 runs"
)]
#[case::missed_target(
    r#""kind":"perf","setup":"s","metrics":[{"name":"load","unit":"ms","better":"lower","target":2,"before":[9,9,9],"after":[3,3,3]}]"#,
    "misses its target"
)]
#[case::no_gain(
    r#""kind":"perf","setup":"s","metrics":[{"name":"rate","unit":"rps","better":"higher","before":[9,9,9],"after":[3,3,3]}]"#,
    "no metric improved"
)]
#[case::outside(
    r#""kind":"screenshot","after":"../../../outside.png""#,
    "must be inside"
)]
#[case::secret(r#""kind":"transcript","after":"out.txt""#, "credential")]
#[case::still_recording(r#""kind":"recording","after":"a.png""#, "a GIF or a video")]
fn check_reports_weak_evidence_without_calling_gh(#[case] entry: &str, #[case] why: &str) {
    let (exit, err, calls) = call("version: 1\n", &one(entry), &["app", "r.json", "--check"]);

    assert_eq!(exit, Exit::Code(1));
    assert!(err.contains(why), "{err}");
    assert_eq!(calls, Vec::<String>::new());
}

#[rstest]
#[case::shared_pair(
    r#""kind":"screenshot","before":"b.png","after":"a.png""#,
    r#""kind":"screenshot","before":"b.png","after":"a.png""#,
    "B Again: uses the same files as A"
)]
#[case::renamed_copy(
    r#""kind":"screenshot","after":"a.png""#,
    r#""kind":"screenshot","after":"a-copy.png""#,
    "B Again: uses the same files as A"
)]
#[case::unchanged_picture(
    r#""kind":"screenshot","before":"b.png","after":"a.png""#,
    r#""kind":"screenshot","changed":true,"before":"a-copy.png","after":"a.png""#,
    "B Again: `before` and `after` are identical"
)]
#[case::unchanged_text(
    r#""kind":"screenshot","after":"a.png""#,
    r#""kind":"transcript","changed":true,"before":"t.txt","after":"t-copy.txt""#,
    "B Again: `before` and `after` are identical"
)]
fn check_reports_reused_evidence(#[case] first: &str, #[case] second: &str, #[case] why: &str) {
    let manifest = format!(
        r#"{{"receipts":[{{"id":"A","title":"Login",{first}}},{{"id":"B","title":"Again",{second}}}]}}"#
    );
    let (exit, err, _calls) = call("version: 1\n", &manifest, &["app", "r.json", "--check"]);

    assert_eq!(exit, Exit::Code(1));
    assert!(err.contains(why), "{err}");
}

#[rstest]
#[case::shared_start(
    r#""kind":"screenshot","before":"b.png","after":"a.png""#,
    r#""kind":"screenshot","after":"b.png""#
)]
#[case::waived(
    r#""kind":"screenshot","after":"a.png""#,
    r#""kind":"screenshot","after":"a.png","waived":"same view""#
)]
fn check_accepts_distinct_or_waived_evidence(#[case] first: &str, #[case] second: &str) {
    let manifest = format!(
        r#"{{"receipts":[{{"id":"A","title":"Login",{first}}},{{"id":"B","title":"Again",{second}}}]}}"#
    );
    let (exit, err, _calls) = call("version: 1\n", &manifest, &["app", "r.json", "--check"]);

    assert_eq!(exit, Exit::Code(0), "{err}");
}

#[rstest]
#[case::off("version: 1\n", &["app", "r.json"], "pr-artifacts")]
#[case::unclaimed_pr("pr-artifacts: true\n", &["app", "r.json", "--pr", "8"], "does not claim acme/app#8")]
#[case::unclaimed_repo("pr-artifacts: true\n", &["lib", "r.json"], "does not claim lib")]
#[case::gap("pr-artifacts: true\n", &["app", "r.json"], "receipt gap")]
fn refuses_before_calling_gh(#[case] config: &str, #[case] args: &[&str], #[case] why: &str) {
    let (exit, err, calls) = call(config, &one(r#""kind":"screenshot""#), args);

    assert_eq!(exit, Exit::Code(1));
    assert!(err.contains(why), "{err}");
    assert_eq!(calls, Vec::<String>::new());
}

#[test]
fn a_benchmark_of_one_number_renders_a_table_and_no_chart() {
    let receipt: Receipt = serde_json::from_str(
        r#"{"id":"P","title":"Load","kind":"perf","setup":"10k rows","metrics":[{"name":"load","unit":"ms","better":"lower","before":[210,200,190],"after":[100,90,110]}]}"#,
    )
    .expect("receipt");
    let document = markdown(
        &[Section {
            title: &receipt.title,
            kind: receipt.kind,
            evidence: Evidence::Perf {
                setup: "10k rows",
                metrics: &receipt.metrics,
                chart: None,
            },
        }],
        None,
    );

    assert!(
        document.contains(
            "| load (ms) | None | 200 | 210 / 200 / 190 | 100 | 100 / 90 / 110 | -50.0% (better) |"
        ),
        "{document}"
    );
    assert!(!document.contains("mermaid"), "{document}");
}

#[rstest]
#[case::two_metrics(&["lower", "lower"], None, None)]
#[case::mixed_directions(&["lower", "lower", "higher"], None, None)]
#[case::three_metrics(
    &["lower", "lower", "lower"],
    None,
    Some("x-axis [\"m2\", \"m1\", \"m0\"]\n  y-axis 0 --> 165\n  bar [25, 50, 150]")
)]
#[case::own_chart(&["lower", "lower", "lower"], Some("gantt"), Some("```mermaid\ngantt\n```"))]
fn a_benchmark_charts_only_what_the_table_cannot_show(
    #[case] directions: &[&str],
    #[case] own: Option<&str>,
    #[case] shown: Option<&str>,
) {
    let metrics: Vec<Metric> = directions
        .iter()
        .zip([50, 150, 25])
        .enumerate()
        .map(|(at, (better, after))| {
            let name = format!("m{}", [1, 0, 2].get(at).expect("name"));
            serde_json::from_value(serde_json::json!({"name": name, "unit": "ms",
                "better": better, "before": [100], "after": [after]}))
            .expect("metric")
        })
        .collect();
    let document = markdown(
        &[Section {
            title: "Load",
            kind: Kind::Perf,
            evidence: Evidence::Perf {
                setup: "10k rows",
                metrics: &metrics,
                chart: own.map(str::to_owned),
            },
        }],
        None,
    );

    match shown {
        Some(shown) => assert!(document.contains(shown), "{document}"),
        None => assert!(!document.contains("mermaid"), "{document}"),
    }
}

#[rstest]
#[case::small(0.0012, "0.0012")]
#[case::whole(200.0, "200")]
#[case::zero(0.0, "0")]
fn a_value_keeps_its_leading_digits(#[case] value: f64, #[case] shown: &str) {
    assert_eq!(render::number(value), shown);
}

#[test]
fn a_second_run_replaces_the_first_block() {
    let first = spliced("top", "one");

    assert_eq!(
        spliced(&format!("{first}\nbottom"), "two"),
        "top\n\n<!-- receipts:start -->\ntwo\n<!-- receipts:end -->\nbottom"
    );
}

#[test]
fn nothing_inline_keeps_the_place_for_a_later_run() {
    let first = spliced("a\n<!-- receipts -->\nz", "");

    assert_eq!(
        first,
        "a\n<!-- receipts:start -->\n<!-- receipts:end -->\nz"
    );
    assert_eq!(
        spliced(&first, "one"),
        "a\n<!-- receipts:start -->\none\n<!-- receipts:end -->\nz"
    );
}

#[test]
fn a_compared_still_shows_only_its_new_picture_in_the_body() {
    let picture = |path: &str| Media {
        path: path.to_owned(),
        video: false,
    };
    let sections = [Section {
        title: "Menu",
        kind: Kind::Screenshot,
        evidence: Evidence::Media {
            before: Some(picture("b.png")),
            after: picture("a.png"),
        },
    }];
    let compared = Compared {
        url: Some("https://github.test/art/4".to_owned()),
        sections: vec![0],
        omitted: Vec::new(),
    };
    let document = markdown(&sections, Some(&compared));

    assert_eq!(
        inline_part(&document),
        Some(
            "[Screenshot diff](https://github.test/art/4): compare with the baseline\n\n**Menu**\n\n![Menu](a.png)"
        )
    );
    assert!(
        document.ends_with("**Menu: baseline**\n\n![Menu baseline](b.png)"),
        "{document}"
    );
}

#[rstest]
#[case::screenshot(Kind::Screenshot, 16, 1, 0)]
#[case::gif_recording(Kind::Recording, 16, 0, 0)]
#[case::over_the_cap(Kind::Screenshot, 2 * 1024 * 1024, 0, 1)]
fn only_stills_that_fit_go_on_the_diff_page(
    #[case] kind: Kind,
    #[case] bytes: usize,
    #[case] paired: usize,
    #[case] left_out: usize,
) {
    let dir = tempfile::tempdir().expect("tempdir");
    let picture = |name: &str| {
        let path = dir.path().join(name);

        std::fs::write(&path, vec![0; bytes]).expect("picture");
        Media {
            path: path.display().to_string(),
            video: false,
        }
    };
    let sections = [Section {
        title: "Menu",
        kind,
        evidence: Evidence::Media {
            before: Some(picture("b")),
            after: picture("a"),
        },
    }];
    let (pairs, omitted) = pairs(&sections);

    assert_eq!((pairs.len(), omitted.len()), (paired, left_out));
}
