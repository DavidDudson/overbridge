//! `watch wake` refusals: each is checked before anything is sent.

mod common;

use common::{Res, drive, world};
use ob_mux::exec::System;
use ob_mux::tmux::{Client, Options};
use pretty_assertions::assert_eq;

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
