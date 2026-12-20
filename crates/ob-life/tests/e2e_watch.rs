//! `watch wake` refusals: each is checked before anything is sent.

mod common;
mod tmux;

use common::{Res, drive, drive_with, world};
use ob_mux::exec::System;
use ob_mux::tmux::{Client, Options};
use pretty_assertions::assert_eq;
use tmux::{Server, args};

fn wake(reference: &str) -> Res<(i32, String, String)> {
    let world = world("send")?;
    let mux = Client::new(System::default(), Options::default());
    let words = ["watch".to_owned(), "wake".to_owned(), reference.to_owned()];
    let ran = drive(&world, None, &words, &mux, &[])?;

    Ok((ran.code, ran.out, ran.err))
}

#[test]
fn a_reference_that_is_not_a_pr_is_refused() -> Res<()> {
    assert_eq!(
        wake("nonsense")?,
        (
            1,
            String::new(),
            "overbridge: not a PR reference: nonsense; pass owner/repo#number".to_owned()
        )
    );

    Ok(())
}

#[test]
fn a_pr_missing_from_the_prs_list_is_refused() -> Res<()> {
    assert_eq!(
        wake("o/r#7")?,
        (
            1,
            String::new(),
            "overbridge: o/r#7 is not open on the @prs list; refresh it with r first".to_owned()
        )
    );

    Ok(())
}

#[test]
fn an_idle_local_review_workspace_is_iceboxed() -> Res<()> {
    let server = Server::start("local-review");
    let world = world("send")?;
    let meta = world.root.join(".overbridge");
    let head = std::process::Command::new("git")
        .args([
            "-C",
            &world.root.join("w2/app").display().to_string(),
            "rev-parse",
            "HEAD",
        ])
        .output()?;
    let sha = String::from_utf8(head.stdout)?.trim().to_owned();
    let state_file = meta.join("state.json");
    let mut state: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&state_file)?)?;

    state["workspaces"]["w2"]["localReview"] = serde_json::json!({"summary": "s", "at": "2026-01-01T00:00:00.000Z", "heads": {"app": sha}});
    std::fs::write(&state_file, serde_json::to_string_pretty(&state)?)?;
    std::fs::create_dir_all(meta.join("agent"))?;
    let now = u64::try_from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_millis(),
    )?;

    std::fs::write(
        meta.join("agent/w2.json"),
        format!(r#"{{"state":"idle","at":{}}}"#, now - 7_200_000),
    )?;

    let ran = drive_with(
        &world,
        None,
        &args(&["watch", "effect", "local-review"]),
        &server.client("ob"),
        &[],
        "{}",
    )?;
    let after: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&state_file)?)?;

    assert_eq!(
        ran.out.trim(),
        r#"{"ok":true,"value":["w2"]}"#,
        "{}",
        ran.err
    );
    assert_eq!(
        after["workspaces"]["w2"]["iceboxed"]["reason"],
        "local review"
    );

    Ok(())
}
