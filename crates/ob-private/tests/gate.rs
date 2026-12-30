//! The gate over a made-up workspace and a fake GitHub.

#![expect(clippy::unwrap_used, reason = "a helper of a test fails the test")]

use std::time::UNIX_EPOCH;

use ob_private::{Gate, Refusal, Visibility};
use pretty_assertions::assert_eq;
use rstest::rstest;
use serde_json::json;

fn github(slug: &str) -> Option<Visibility> {
    match slug {
        "jdoe/tool" => Some(Visibility::Public),
        "jdoe/vault" => Some(Visibility::Private),
        _ => None,
    }
}

fn workspace() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("repos.toml"),
        "[repos.tool]\nurl = 'https://github.com/jdoe/tool'\n[repos.vault]\nurl = 'git@github.com:jdoe/vault.git'\n",
    )
    .unwrap();
    dir
}

/// The matched words of a refused write.
fn refused(dir: &tempfile::TempDir, target: Option<&str>, text: &str) -> Vec<String> {
    let config = json!({"private": {"terms": ["initech", "globex"], "allow": ["globex"]}});
    let gate = Gate {
        root: dir.path(),
        config: &config,
        home: Some("/home/pat"),
        user: Some("pat"),
        now: UNIX_EPOCH,
        lookup: &github,
    };

    match gate.check(target, &[("body", text)]) {
        Err(Refusal::Found(found)) => found.into_iter().map(|one| one.matched).collect(),
        _ => Vec::new(),
    }
}

#[rstest]
#[case::private_repo(Some("jdoe/tool"), "see vault", &["vault"])]
#[case::private_target(Some("jdoe/vault"), "see vault", &[])]
#[case::unknown_target(Some("jdoe/other"), "see vault", &["vault"])]
#[case::no_slug(None, "see vault", &["vault"])]
#[case::configured_term(Some("jdoe/tool"), "for Initech", &["Initech"])]
#[case::allowed_term(Some("jdoe/tool"), "for Globex", &[])]
#[case::user(Some("jdoe/tool"), "ask pat", &["pat"])]
#[case::public_owner(Some("jdoe/tool"), "by jdoe", &[])]
fn refuses_private_words_bound_for_a_public_repo(
    #[case] target: Option<&str>,
    #[case] text: &str,
    #[case] want: &[&str],
) {
    assert_eq!(refused(&workspace(), target, text), want);
}

#[test]
fn an_allowed_finding_passes() {
    let dir = workspace();
    let check = |config: &serde_json::Value| {
        Gate {
            root: dir.path(),
            config,
            home: None,
            user: None,
            now: UNIX_EPOCH,
            lookup: &github,
        }
        .check(Some("jdoe/tool"), &[("title", "vault")])
    };
    let Err(Refusal::Found(found)) = check(&json!({})) else {
        panic!("not refused");
    };
    let id = &found.first().unwrap().id;

    assert_eq!(check(&json!({"private": {"allow": [id]}})), Ok(()));
}
