//! The welcome's page: what the flow says, with its footer.

use std::rc::Rc;

use gpui::{
    AnyElement, App, Div, FontWeight, InteractiveElement as _, IntoElement as _,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    px, rgb,
};
use ob_gui_api::control_ids::{
    WELCOME_AUTOMATION, WELCOME_BACK, WELCOME_NEXT, WELCOME_PROFILE, WELCOME_REVIEW,
    WELCOME_SETTINGS, WELCOME_SKIP,
};
use ob_gui_api::metrics::{TextStyle, radius, space, text, welcome};
use ob_gui_api::{Theme, Token};
use ob_gui_views::{
    AutomationKey, AutomationView, ProfileChoice, ProfileView, ReviewLine, WelcomeFlow, WelcomePage,
};

use crate::controls::button::{Button, Variant};
use crate::controls::segmented_control::SegmentedControl;
use crate::settings_view::space_px;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Act {
    Skip,
    Back,
    Next,
    Pick(ProfileChoice),
    /// A key's segment on the review page.
    Set(&'static str, usize),
    /// The choice picked on an automation control.
    Automation(AutomationKey, usize),
    /// Finishes, then opens Settings.
    Settings,
}

pub(crate) type OnAct = Rc<dyn Fn(Act, &mut Window, &mut App)>;

fn words(style: TextStyle, theme: &Theme, token: Token, text: impl Into<String>) -> Div {
    div()
        .text_size(px(f32::from(style.size)))
        .line_height(px(f32::from(style.line_height)))
        .font_weight(FontWeight(f32::from(style.weight)))
        .text_color(rgb(theme.color(token).hex()))
        .child(text.into())
}

fn features(page: WelcomePage, theme: &Theme) -> Div {
    div()
        .grid()
        .grid_cols(2)
        .gap(space_px(space::S12))
        .children(page.features().iter().map(|(name, says)| {
            div()
                .flex()
                .flex_col()
                .gap(space_px(space::S8))
                .p(space_px(space::S16))
                .border_1()
                .border_color(rgb(theme.color(Token::Line).hex()))
                .rounded(space_px(radius::CONTROL))
                .child(words(text::LABEL_STRONG, theme, Token::InkBright, *name))
                .child(words(text::READING, theme, Token::Ink, *says))
        }))
}

/// A row of the profile table: what it is about, then one cell per choice.
fn table_row(theme: &Theme, first: Div, cells: impl IntoIterator<Item = Div>) -> Div {
    div()
        .flex()
        .gap(space_px(space::S12))
        .py(space_px(space::S4))
        .border_b_1()
        .border_color(rgb(theme.color(Token::Line).hex()))
        .child(first.flex_1().min_w_0())
        .children(cells.into_iter().map(|cell| cell.flex_1().min_w_0()))
}

fn profile(view: Option<&ProfileView>, theme: &Theme, on_act: &OnAct) -> Div {
    let Some(view) = view else {
        return reading(theme);
    };
    let choices = view.choices.iter().map(|&choice| {
        let on_act = Rc::clone(on_act);
        let picked = choice == view.picked;
        let mark = if picked { "◉" } else { "○" };
        div().child(
            Button::new(
                SharedString::from(format!("welcome-profile-{}", choice.name())),
                format!("{mark} {}", choice.name()),
                theme,
            )
            .variant(if picked {
                Variant::Primary
            } else {
                Variant::Secondary
            })
            .on_press(WELCOME_PROFILE, move |_, window, cx| {
                on_act(Act::Pick(choice), window, cx);
            }),
        )
    });
    let lines = view.lines.iter().map(|line| {
        let about = div()
            .flex()
            .flex_col()
            .child(words(text::READING, theme, Token::Ink, line.label))
            .children(
                line.locked
                    .as_deref()
                    .map(|locked| words(text::CAPTION, theme, Token::InkMuted, locked)),
            );
        let cells = view.choices.iter().zip(&line.says).map(|(&choice, &says)| {
            let ink = if choice == view.picked {
                Token::InkBright
            } else {
                Token::InkMuted
            };
            words(text::READING, theme, ink, says)
        });

        table_row(theme, about, cells)
    });

    div()
        .flex()
        .flex_col()
        // above the table, so a short window shows it without scrolling
        .child(words(
            text::LABEL_STRONG,
            theme,
            Token::InkBright,
            "Hands-off: work in your own repos can merge with no human step.",
        ))
        .child(words(
            text::CAPTION,
            theme,
            Token::InkMuted,
            "A value set in config.yml, or a repo's own setting, keeps that value.",
        ))
        .child(table_row(theme, div(), choices))
        .children(lines)
}

/// What the pages after the features read from the settings; none until they are read.
#[derive(Debug, Default)]
pub(crate) struct Read {
    pub(crate) profile: Option<ProfileView>,
    pub(crate) review: Option<Vec<ReviewLine>>,
    pub(crate) automation: Option<AutomationView>,
}

fn reading(theme: &Theme) -> Div {
    words(
        text::READING,
        theme,
        Token::InkMuted,
        "Reading your settings…",
    )
}

fn review_row(line: &ReviewLine, theme: &Theme, on_act: &OnAct) -> Div {
    let about = div()
        .flex()
        .flex_col()
        .child(words(text::READING, theme, Token::InkBright, line.label))
        .children(
            (!line.detail.is_empty())
                .then(|| words(text::CAPTION, theme, Token::InkMuted, line.detail)),
        )
        .children(
            line.locked
                .as_deref()
                .map(|locked| words(text::CAPTION, theme, Token::InkMuted, locked)),
        );
    let segments = SegmentedControl::new(
        SharedString::from(format!("welcome-{}", line.key)),
        line.segments.iter().copied(),
        line.selected,
        theme,
    );
    let control = if line.locked.is_some() {
        segments
    } else {
        let (key, on_act) = (line.key, Rc::clone(on_act));
        segments.on_press(
            &vec![WELCOME_REVIEW; line.segments.len()],
            move |index, window: &mut Window, cx: &mut App| {
                on_act(Act::Set(key, index), window, cx);
            },
        )
    };

    div()
        .flex()
        .items_center()
        .justify_between()
        .gap(space_px(space::S16))
        .py(space_px(space::S4))
        .border_b_1()
        .border_color(rgb(theme.color(Token::Line).hex()))
        .child(about.flex_1().min_w_0())
        .child(div().flex_none().child(control))
}

fn review(lines: Option<&[ReviewLine]>, theme: &Theme, on_act: &OnAct) -> Div {
    let Some(lines) = lines else {
        return reading(theme);
    };

    div()
        .flex()
        .flex_col()
        .children(lines.iter().map(|line| review_row(line, theme, on_act)))
        .child(words(
            text::CAPTION,
            theme,
            Token::InkMuted,
            "A repo's overbridge.yml can override plan approval. Per-repo values live in Settings.",
        ))
}

fn automation(view: Option<&AutomationView>, theme: &Theme, on_act: &OnAct) -> Div {
    let Some(view) = view else {
        return reading(theme);
    };
    let rows = view.rows.iter().map(|row| {
        let segments = SegmentedControl::new(
            SharedString::from(format!("welcome-{}", row.label)),
            row.choices.iter().copied(),
            row.selected.unwrap_or(row.choices.len()),
            theme,
        );
        let segments = if row.locked.is_some() {
            segments
        } else {
            let (key, on_act) = (row.key, Rc::clone(on_act));
            segments.on_press(
                &vec![WELCOME_AUTOMATION; row.choices.len()],
                move |choice, window, cx| on_act(Act::Automation(key, choice), window, cx),
            )
        };
        let about = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .gap(space_px(space::S4))
            .child(words(
                text::LABEL_STRONG,
                theme,
                Token::InkBright,
                row.label,
            ))
            .child(words(text::CAPTION, theme, Token::InkMuted, row.says))
            .children(
                row.locked
                    .as_deref()
                    .map(|locked| words(text::CAPTION, theme, Token::InkMuted, locked)),
            );

        let per_repo = (row.key == AutomationKey::AutoMerge).then(|| {
            let on_act = Rc::clone(on_act);
            Button::new("welcome-settings", "Finish and set per repo", theme)
                .variant(Variant::Secondary)
                .on_press(WELCOME_SETTINGS, move |_, window, cx| {
                    on_act(Act::Settings, window, cx);
                })
        });

        div()
            .flex()
            .items_center()
            .gap(space_px(space::S16))
            .pb(space_px(space::S12))
            .border_b_1()
            .border_color(rgb(theme.color(Token::Line).hex()))
            .child(about)
            .children(per_repo.map(|button| div().flex_none().child(button)))
            .child(div().flex_none().child(segments))
    });
    let merges = div()
        .flex()
        .flex_col()
        .gap(space_px(space::S4))
        .p(space_px(space::S12))
        .border_1()
        .border_color(rgb(theme.color(Token::Line).hex()))
        .rounded(space_px(radius::CONTROL))
        .child(words(
            text::LABEL_STRONG,
            theme,
            Token::InkBright,
            "What merges without you",
        ))
        .children(
            view.merges
                .iter()
                .map(|says| words(text::READING, theme, Token::Ink, *says)),
        );
    div()
        .flex()
        .flex_col()
        .gap(space_px(space::S12))
        .children(rows)
        .child(merges)
}

fn footer(flow: WelcomeFlow, theme: &Theme, on_act: &OnAct) -> Div {
    let button = |id: &'static str, label: &'static str, variant, control, act| {
        let on_act = Rc::clone(on_act);
        Button::new(id, label, theme)
            .variant(variant)
            .on_press(control, move |_, window, cx| on_act(act, window, cx))
    };
    let next = if flow.is_last() { "Finish" } else { "Next" };

    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_between()
        .pt(space_px(space::S16))
        .border_t_1()
        .border_color(rgb(theme.color(Token::Line).hex()))
        .child(words(
            text::LABEL,
            theme,
            Token::InkMuted,
            "Skip: nothing changes",
        ))
        .child(
            div()
                .flex()
                .gap(space_px(space::S8))
                .child(button(
                    "welcome-skip",
                    "Skip",
                    Variant::Secondary,
                    WELCOME_SKIP,
                    Act::Skip,
                ))
                .children(flow.has_back().then(|| {
                    button(
                        "welcome-back",
                        "Back",
                        Variant::Secondary,
                        WELCOME_BACK,
                        Act::Back,
                    )
                }))
                .child(button(
                    "welcome-next",
                    next,
                    Variant::Primary,
                    WELCOME_NEXT,
                    Act::Next,
                )),
        )
}

pub(crate) fn screen(flow: WelcomeFlow, read: &Read, theme: &Theme, on_act: &OnAct) -> AnyElement {
    let (at, of) = flow.position();
    let head = div()
        .flex()
        .justify_between()
        .child(words(
            text::CAPTION,
            theme,
            Token::InkMuted,
            "Welcome to overbridge",
        ))
        .children((of > 1).then(|| {
            words(
                text::CAPTION,
                theme,
                Token::InkMuted,
                format!("{at} of {of}"),
            )
        }));

    div()
        .size_full()
        .flex()
        .justify_center()
        .child(
            div()
                .debug_selector(|| "welcome".to_owned())
                .flex()
                .flex_col()
                .size_full()
                .max_w(px(welcome::PAGE_MAX))
                .p(space_px(space::S32))
                .gap(space_px(space::S16))
                .child(head)
                .children(
                    flow.page()
                        .map(|page| words(text::TITLE, theme, Token::InkBright, page.title())),
                )
                .child(
                    div()
                        .id("welcome-page")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .children(flow.page().map(|page| match page {
                            WelcomePage::Features => features(page, theme),
                            WelcomePage::Profile => profile(read.profile.as_ref(), theme, on_act),
                            WelcomePage::Review => review(read.review.as_deref(), theme, on_act),
                            WelcomePage::Automation => {
                                automation(read.automation.as_ref(), theme, on_act)
                            }
                        })),
                )
                .child(footer(flow, theme, on_act)),
        )
        .into_any_element()
}
