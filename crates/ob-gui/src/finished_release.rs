//! How far a finished workspace's change has got towards release, worded and drawn as the Repos screen does.

use std::rc::Rc;

use gpui::{App, Div, InteractiveElement as _, ParentElement as _, Styled as _, Window, div, px};
use ob_gui_api::control_ids::FINISHED_REPO;
use ob_gui_api::metrics::space;
use ob_gui_api::{Theme, Token};
use ob_proto::gui::{FinishedRelease, ReleaseStepState};

use crate::controls::button::{Button, Variant};
use crate::controls::paint;
use crate::repos_release::{state_token, steps_words, strip};

pub(crate) type OnRepo = Rc<dyn Fn(&str, &mut Window, &mut App)>;

/// Where the change is, in a few words, with the colour of that state.
pub(crate) fn words(release: &FinishedRelease) -> (String, Token) {
    let (words, state) = match &release.released {
        Some(name) => (format!("Released in {name}"), ReleaseStepState::Done),
        None if release.steps.is_empty() => (
            "Waiting for the next release".to_owned(),
            ReleaseStepState::Waiting,
        ),
        // every step proven, and the release itself not read yet
        None => steps_words(&release.steps)
            .unwrap_or_else(|| ("Releasing".to_owned(), ReleaseStepState::Running)),
    };

    (words, state_token(state))
}

/// The words, a button to the repo's page and the strip of release steps.
pub(crate) fn block(release: &FinishedRelease, theme: &Theme, on_repo: &OnRepo) -> Div {
    let (words, token) = words(release);
    let repo = release.repo.clone();
    let on_repo = Rc::clone(on_repo);
    let button = Button::new("finished-repo", format!("Open {}", release.repo), theme)
        .variant(Variant::Ghost)
        .on_press(FINISHED_REPO, move |_, window, cx| {
            on_repo(&repo, window, cx);
        });

    div()
        .debug_selector(|| "finished-release".to_owned())
        .flex()
        .flex_col()
        .gap(px(f32::from(space::S8)))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(f32::from(space::S8)))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(paint(theme, Some(token)))
                        .child(words),
                )
                .child(button),
        )
        .children(strip(&release.repo, &release.steps, theme))
}

#[cfg(test)]
mod tests {
    use ob_gui_api::Token;
    use ob_proto::gui::{FinishedRelease, ReleaseStep, ReleaseStepKind, ReleaseStepState};
    use pretty_assertions::assert_eq;

    use super::words;

    type Case = (
        Option<&'static str>,
        &'static [(ReleaseStepKind, ReleaseStepState)],
        &'static str,
        Token,
    );

    const CASES: &[Case] = &[
        (Some("v2"), &[], "Released in v2", Token::StatusDone),
        (
            None,
            &[],
            "Waiting for the next release",
            Token::StatusAttention,
        ),
        (
            None,
            &[(ReleaseStepKind::Build, ReleaseStepState::Running)],
            "Build running",
            Token::StatusRunning,
        ),
        // every step proven, the release not read yet
        (
            None,
            &[(ReleaseStepKind::Tag, ReleaseStepState::Done)],
            "Releasing",
            Token::StatusRunning,
        ),
    ];

    #[test]
    fn says_where_the_change_is() {
        for &(released, steps, said, token) in CASES {
            let release = FinishedRelease {
                repo: "app".to_owned(),
                released: released.map(str::to_owned),
                steps: steps
                    .iter()
                    .map(|&(kind, state)| ReleaseStep {
                        kind,
                        state,
                        detail: None,
                    })
                    .collect(),
            };

            assert_eq!(words(&release), (said.to_owned(), token));
        }
    }
}
