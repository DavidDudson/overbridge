use std::cell::RefCell;

use rstest::rstest;

use super::*;
use crate::pr_thread::Held;

const PNG: &[u8] = b"\x89PNG\r\n\x1a\nrest";

/// A `gh` that uploads: it answers each step and keeps the calls.
struct Fake {
    enabled_pr: u64,
    calls: RefCell<Vec<String>>,
}

impl Host for Fake {
    fn gh(&self, args: &[&str]) -> GhOut {
        self.calls.borrow_mut().push(args.join(" "));
        let stdout = match args {
            ["pr-artifact", "list", ..] => r#"[{"name":"screenshots","number":3}]"#,
            ["pr-artifact", "view", ..] => {
                r#"{"body":"![a](https://github.test/a.png)","url":"https://github.test/art/3"}"#
            }
            ["api", _, "--jq", ..] => {
                "hint: if you need to wait for review\n  - Event subscriptions are in preview and may not be enabled for your account.\nintro\n<!-- screenshots -->\n"
            }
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
            prs: BTreeSet::from([self.enabled_pr]),
            branches: BTreeSet::new(),
        }])
    }

    fn is_review(&self, _ws: &str) -> bool {
        false
    }

    fn refresh(&self, _slug: &str, _pr: u64) -> String {
        "refreshed".to_owned()
    }
}

fn world(config: &str) -> (tempfile::TempDir, Env) {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path().canonicalize().expect("root");

    std::fs::create_dir_all(root.join("w/app")).expect("worktree");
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
    std::fs::write(root.join("w/app/overbridge.yml"), config).expect("config");
    std::fs::write(root.join("w/app/after.png"), PNG).expect("png");
    std::fs::write(root.join("w/app/notes.png"), "secret").expect("text");
    std::fs::write(root.join("outside.png"), PNG).expect("outside");
    let env = Env {
        cwd: root.join("w/app"),
        name: Some("w".to_owned()),
        root,
    };

    (dir, env)
}

fn call(config: &str, args: &[&str]) -> (Exit, String, Vec<String>) {
    let (_dir, env) = world(config);
    let host = Fake {
        enabled_pr: 7,
        calls: RefCell::default(),
    };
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

#[test]
fn publishes_and_puts_the_uploaded_images_at_the_marker() {
    let (exit, err, calls) = call("pr-artifacts: true\n", &["app", "Login=after.png"]);

    assert_eq!(exit, Exit::Code(0), "{err}");
    assert!(calls[0].starts_with("pr-artifact publish 7 -R acme/app --name screenshots"));
    assert_eq!(
        calls.last().expect("patch"),
        "api -X PATCH repos/acme/app/pulls/7 -f body=intro\n<!-- screenshots:start -->\n![a](https://github.test/a.png)\n\n[Screenshots artifact](https://github.test/art/3)\n<!-- screenshots:end -->"
    );
}

#[test]
fn an_image_used_twice_is_attached_once() {
    let (exit, err, calls) = call(
        "pr-artifacts: true\n",
        &["app", "Light=after.png", "Dark=after.png"],
    );

    assert_eq!(exit, Exit::Code(0), "{err}");
    assert_eq!(calls[0].matches("--attach").count(), 1);
}

#[rstest]
#[case::off("version: 1\n", &["app", "a=after.png"], "pr-artifacts")]
#[case::outside("pr-artifacts: true\n", &["app", "a=../../outside.png"], "must be inside")]
#[case::not_an_image("pr-artifacts: true\n", &["app", "a=notes.png"], "is not a PNG")]
#[case::unclaimed_pr("pr-artifacts: true\n", &["app", "a=after.png", "--pr", "8"], "does not claim acme/app#8")]
#[case::unclaimed_repo("pr-artifacts: true\n", &["lib", "a=after.png"], "does not claim lib")]
fn refuses_before_calling_gh(#[case] config: &str, #[case] args: &[&str], #[case] why: &str) {
    let (exit, err, calls) = call(config, args);

    assert_eq!(exit, Exit::Code(1));
    assert!(err.contains(why), "{err}");
    assert_eq!(calls, Vec::<String>::new());
}

#[test]
fn changed_views_make_a_table_and_new_ones_stand_alone() {
    let shot = |label: &str, before: Option<&str>| Shot {
        label: label.to_owned(),
        before: before.map(str::to_owned),
        after: "/a.png".to_owned(),
    };

    assert_eq!(
        markdown(&[shot("New", None), shot("Old", Some("/b.png"))]),
        "| | Before | After |\n|---|---|---|\n| Old | ![Old before](/b.png) | ![Old after](/a.png) |\n\n**New**\n\n![New](/a.png)"
    );
}

#[test]
fn a_second_run_replaces_the_first_block() {
    let first = spliced("top", "one", "u");

    assert_eq!(
        spliced(&format!("{first}\nbottom"), "two", "u"),
        "top\n\n<!-- screenshots:start -->\ntwo\n\n[Screenshots artifact](u)\n<!-- screenshots:end -->\nbottom"
    );
}
