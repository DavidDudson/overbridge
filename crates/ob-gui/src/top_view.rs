//! The one row under the context header: lineage chips and configured buttons, what does not fit behind ⋯. Every colour is a
//! theme [`Token`]; each line's text comes from the pane's [`TopView`], and a click is handed back as a [`Click`].

use std::rc::Rc;

use gpui::{
    App, Div, InteractiveElement as _, IntoElement as _, ParentElement as _, Stateful, Styled as _,
    Window, div, px, rgb,
};
use ob_gui_api::control_ids::TOP_BUTTON;
use ob_gui_api::metrics::{radius, size, space};
use ob_gui_api::{Theme, Token};
use ob_gui_views::{ButtonView, LineView, Tone, TopView};

use crate::actions::DOWN;
use crate::click_log::Press as _;
use crate::controls::button::Button;
use crate::controls::clickable::Clickable as _;
use crate::controls::view_header::{Control, ViewHeader, button_width};
use crate::overlays::context_menu::{Entry, Item};
use crate::top_host::Click;

pub(crate) type OnClick = Rc<dyn Fn(Click, &mut Window, &mut App)>;

pub(crate) const fn tone_token(tone: Tone) -> Token {
    match tone {
        Tone::Merged => Token::StageMerged,
        Tone::Good => Token::StatusDone,
        Tone::Bad => Token::StatusFailed,
        Tone::Warn => Token::StatusAttention,
        Tone::Muted => Token::InkMuted,
    }
}

/// The plain text colour for a name the pane does not know.
pub(crate) fn color_token(name: Option<&str>) -> Token {
    match name {
        Some("red") => Token::StatusFailed,
        Some("green") => Token::StatusDone,
        Some("yellow") => Token::StatusAttention,
        Some("blue") => Token::StatusRunning,
        Some("purple") => Token::StageMerged,
        Some("cyan") => Token::Ansi(6),
        Some("grey") => Token::InkMuted,
        Some(_) | None => Token::Ink,
    }
}

fn paint(theme: &Theme, token: Token) -> gpui::Rgba {
    rgb(theme.color(token).hex())
}

fn words(theme: &Theme, token: Token, text: impl Into<String>) -> Div {
    div()
        .flex_none()
        .text_color(paint(theme, token))
        .child(text.into())
}

fn dot(theme: &Theme, token: Token) -> Div {
    div()
        .flex_none()
        .size(px(f32::from(size::STATUS_MARK)))
        .rounded_full()
        .bg(paint(theme, token))
}

fn clicked(element: Stateful<Div>, click: Click, on_click: &OnClick) -> Stateful<Div> {
    let on_click = Rc::clone(on_click);

    element.on_press(click.control(), move |_, window, cx| {
        on_click(click, window, cx);
    })
}

fn facts(row: &LineView) -> String {
    row.state
        .into_iter()
        .chain(row.badges.iter().map(String::as_str))
        .collect::<Vec<_>>()
        .join(" · ")
}

fn entry(label: String, refusal: Option<&'static str>, click: Click, on_click: &OnClick) -> Entry {
    let item = Item::new(label);
    let on_click = Rc::clone(on_click);

    Entry::Item(match refusal {
        Some(reason) => item.disabled(reason),
        None => item.on_press(click.control(), move |window, cx| {
            on_click(click, window, cx);
        }),
    })
}

fn line(index: usize, row: &LineView, theme: &Theme, on_click: &OnClick) -> Control {
    let facts = facts(row);
    let label_width = button_width(&row.label).min(f32::from(size::FILTER_FIELD));
    let facts_width = if facts.is_empty() {
        0.0
    } else {
        button_width(&facts)
    };
    let menu_label = if facts.is_empty() {
        row.label.clone()
    } else {
        format!("{} · {facts}", row.label)
    };
    let base = div()
        .id(("top-line", index))
        .flex()
        .flex_none()
        .items_center()
        .gap(px(f32::from(space::S6)))
        .h(px(f32::from(size::CONTROL_BAR)))
        .px(px(f32::from(space::S8)))
        .border_1()
        .border_color(paint(theme, Token::Edge))
        .rounded(px(f32::from(radius::CONTROL)))
        .child(dot(theme, tone_token(row.tone)))
        .child(
            div()
                .max_w(px(f32::from(size::FILTER_FIELD)))
                .truncate()
                .child(row.label.clone()),
        )
        .children((!facts.is_empty()).then(|| words(theme, Token::InkMuted, facts)));
    let inline = if row.openable {
        clicked(base.clickable(theme), Click::Line(index), on_click).into_any_element()
    } else {
        base.into_any_element()
    };

    Control {
        width: label_width + facts_width,
        inline,
        entries: vec![entry(
            menu_label,
            (!row.openable).then_some("No link"),
            Click::Line(index),
            on_click,
        )],
    }
}

fn button(
    index: usize,
    item: &ButtonView,
    down: bool,
    theme: &Theme,
    on_click: &OnClick,
) -> Control {
    let press = Rc::clone(on_click);
    let (text, color) = (item.text.as_str(), item.color.as_deref());
    let mark = color.map(|name| dot(theme, color_token(Some(name))));
    let mark_width = if mark.is_some() {
        f32::from(size::STATUS_MARK + space::S4)
    } else {
        0.0
    };
    let inline = div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(f32::from(space::S4)))
        .children(mark)
        .child(
            Button::new(("top-button", index), text.to_owned(), theme)
                .in_bar()
                .disabled(down)
                .on_press(TOP_BUTTON, move |_, window, cx| {
                    press(Click::Button(index), window, cx);
                }),
        )
        .into_any_element();

    Control {
        width: button_width(text) + mark_width,
        inline,
        entries: vec![entry(
            text.to_owned(),
            down.then_some(DOWN),
            Click::Button(index),
            on_click,
        )],
    }
}

const NOTE_CHARS: usize = 48;

/// The row reserves the note's width, so a long one would push every button into the menu.
fn short(note: &str) -> String {
    let mut chars = note.chars();
    let head: String = chars.by_ref().take(NOTE_CHARS).collect();

    match chars.next() {
        Some(_) => format!("{head}…"),
        None => head,
    }
}

/// None with nothing to say. `note` answers the last press, and `down` means no button can be pressed.
pub(crate) fn row(
    view: &TopView,
    note: Option<&str>,
    down: bool,
    theme: &Theme,
    on_click: &OnClick,
) -> Option<ViewHeader> {
    let lines = view
        .lines
        .iter()
        .enumerate()
        .map(|(index, row)| line(index, row, theme, on_click));
    let buttons = |left: bool| {
        view.buttons
            .iter()
            .enumerate()
            .filter(move |(_, item)| item.left == left)
            .map(|(index, item)| button(index, item, down, theme, on_click))
    };
    let controls: Vec<Control> = buttons(true).chain(lines).chain(buttons(false)).collect();

    (!controls.is_empty() || note.is_some()).then(|| ViewHeader {
        controls,
        hint: note.map(short),
        keep_hint: true,
        ..ViewHeader::default()
    })
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use ob_gui_views::Subject;

    use super::*;

    #[test]
    fn a_long_note_is_cut_and_a_short_one_is_whole() {
        let long = "é".repeat(60);

        assert_eq!(short(&long), format!("{}…", "é".repeat(48)));
        assert_eq!(short("Opened it"), "Opened it");
    }

    #[test]
    fn the_row_holds_each_line_and_button_and_is_absent_with_nothing_to_say() {
        let theme = Theme::darcula();
        let on_click: OnClick = Rc::new(|_, _, _| {});
        let empty = TopView {
            headline: None,
            lines: Vec::new(),
            buttons: Vec::new(),
            notes: Vec::new(),
        };
        let full = TopView {
            lines: vec![LineView {
                subject: Subject::Pr,
                label: "app#7".to_owned(),
                tone: Tone::Warn,
                state: Some("Pending"),
                badges: Vec::new(),
                openable: true,
            }],
            buttons: vec![ButtonView {
                digit: Some(1),
                text: "open".to_owned(),
                color: None,
                left: false,
            }],
            ..empty.clone()
        };
        let shown = |view: &TopView, note| {
            row(view, note, false, &theme, &on_click)
                .map(|header| (header.controls.len(), header.hint))
        };

        assert_eq!(shown(&empty, None), None);
        assert_eq!(
            shown(&empty, Some("Ran app/open")),
            Some((0, Some("Ran app/open".to_owned())))
        );
        assert_eq!(shown(&full, None), Some((2, None)));
    }

    #[test]
    fn a_line_tone_has_its_colour() {
        let table = [
            (Tone::Merged, Token::StageMerged),
            (Tone::Good, Token::StatusDone),
            (Tone::Bad, Token::StatusFailed),
            (Tone::Warn, Token::StatusAttention),
            (Tone::Muted, Token::InkMuted),
        ];
        for (tone, want) in table {
            assert_eq!(tone_token(tone), want);
        }
    }

    #[test]
    fn every_button_colour_name_looks_different() {
        let theme = Theme::darcula();
        let colours: std::collections::BTreeSet<u32> =
            ["red", "green", "yellow", "blue", "purple", "cyan", "grey"]
                .map(|name| theme.color(color_token(Some(name))).hex())
                .into();

        assert_eq!(colours.len(), 7);
    }

    #[test]
    fn a_button_colour_name_maps_to_a_token_and_an_unknown_one_is_plain() {
        let table = [
            (Some("red"), Token::StatusFailed),
            (Some("green"), Token::StatusDone),
            (Some("yellow"), Token::StatusAttention),
            (Some("blue"), Token::StatusRunning),
            (Some("purple"), Token::StageMerged),
            (Some("cyan"), Token::Ansi(6)),
            (Some("grey"), Token::InkMuted),
            (Some("magenta"), Token::Ink),
            (None, Token::Ink),
        ];
        for (name, want) in table {
            assert_eq!(color_token(name), want);
        }
    }
}
