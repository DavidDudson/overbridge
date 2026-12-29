//! For a list too long for a segmented control.

use crate::controls::clickable::Clickable as _;
use gpui::prelude::FluentBuilder as _;
use gpui::transparent_black;
use gpui::{
    App, AppContext as _, Entity, Focusable as _, InteractiveElement as _, IntoElement,
    KeyDownEvent, Keystroke, ParentElement as _, RenderOnce, SharedString, Styled as _, Window,
    div, px,
};
use gpui_component::select::{SearchableVec, Select as LibrarySelect, SelectEvent, SelectState};
use gpui_component::{FocusableExt as _, IndexPath};
use ob_gui_api::control_ids::ControlId;
use ob_gui_api::metrics::{radius, size, space, text};
use ob_gui_api::{Theme, Token};

use super::{paint, ringed_field};
use crate::click_log;

pub(crate) type State = SelectState<SearchableVec<SharedString>>;
type Picked = SelectEvent<SearchableVec<SharedString>>;

const UNFILTERED: usize = 10;

const fn filtered(options: usize) -> bool {
    options > UNFILTERED
}

/// Wraps. None when the match is `selected` itself.
fn jump(options: &[SharedString], selected: Option<usize>, typed: &str) -> Option<usize> {
    let first = selected.map_or(0, |index| index.saturating_add(1));
    let typed = typed.to_lowercase();
    options
        .iter()
        .enumerate()
        .cycle()
        .skip(first)
        .take(options.len())
        .find_map(|(index, option)| option.to_lowercase().starts_with(&typed).then_some(index))
        .filter(|index| Some(*index) != selected)
}

fn type_to(
    state: &Entity<State>,
    options: &[SharedString],
    keystroke: &Keystroke,
    window: &mut Window,
    cx: &mut App,
) {
    let held = keystroke.modifiers;
    let chord = held.control || held.alt || held.platform || held.function;
    let typed = keystroke.key_char.as_deref();
    let Some(typed) = typed.filter(|typed| !chord && !typed.trim().is_empty()) else {
        return;
    };
    state.update(cx, |state, cx| {
        let selected = state.selected_index(cx).map(|index| index.row);
        let Some(row) = jump(options, selected, typed) else {
            return;
        };
        cx.stop_propagation();
        let index = IndexPath::default().row(row);
        state.set_selected_index(Some(index), window, cx);
        cx.emit(SelectEvent::Confirm(options.get(row).cloned()));
    });
}

#[derive(IntoElement)]
pub(crate) struct Select {
    state: Entity<State>,
    options: Vec<SharedString>,
    label: SharedString,
    theme: Theme,
    disabled: bool,
    show_focus: bool,
    layout: Layout,
}

/// Where the select sits: under its label, or in a toolbar row.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Layout {
    Stacked,
    Inline,
    Short,
}

impl Select {
    /// The caller keeps it and subscribes to it for changes. Each pick is recorded here.
    pub(crate) fn state(
        control: ControlId,
        options: &[SharedString],
        selected: usize,
        window: &mut Window,
        cx: &mut App,
    ) -> Entity<State> {
        let items = SearchableVec::new(options.to_vec());
        let searchable = filtered(options.len());
        let state = cx.new(|cx| {
            SelectState::new(items, Some(IndexPath::default().row(selected)), window, cx)
                .searchable(searchable)
        });
        window
            .subscribe(&state, cx, move |_, _: &Picked, window, cx| {
                click_log::record(control, window, cx);
            })
            .detach();
        state
    }

    /// `options` are the ones `state` was made with.
    pub(crate) fn new(
        state: &Entity<State>,
        options: &[SharedString],
        label: impl Into<SharedString>,
        theme: &Theme,
    ) -> Self {
        Self {
            state: state.clone(),
            options: options.to_vec(),
            label: label.into(),
            theme: theme.clone(),
            disabled: false,
            show_focus: false,
            layout: Layout::Stacked,
        }
    }

    pub(crate) const fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// For a toolbar row; the label stays the accessible name.
    pub(crate) const fn inline(mut self) -> Self {
        self.layout = Layout::Inline;
        self
    }

    /// Inline at the width of one short word, for a row that has little room.
    pub(crate) const fn short(mut self) -> Self {
        self.layout = Layout::Short;
        self
    }

    /// For the gallery.
    pub(crate) const fn show_focus(mut self, show: bool) -> Self {
        self.show_focus = show;
        self
    }
}

impl RenderOnce for Select {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let handle = self.state.read(cx).focus_handle(cx);
        let focused = self.show_focus || handle.contains_focused(window, cx);
        let colour = |token| paint(&self.theme, Some(token));
        let ink = if self.disabled {
            Token::InkMuted
        } else {
            Token::InkBright
        };
        let trigger = LibrarySelect::new(&self.state)
            .disabled(self.disabled)
            .focus_ring(false)
            .accessibility_label(self.label.clone())
            .h(px(f32::from(size::CONTROL)))
            .rounded(px(f32::from(radius::CONTROL)))
            .bg(transparent_black())
            .when(!self.disabled, gpui::Styled::cursor_pointer)
            .border_color(colour(if focused { Token::Focus } else { Token::Edge }))
            .text_size(px(f32::from(text::LABEL.size)))
            .text_color(colour(ink));
        let trigger = div()
            .id(("select-fill", self.state.entity_id()))
            .w_full()
            .h(px(f32::from(size::CONTROL)))
            .rounded(px(f32::from(radius::CONTROL)))
            .bg(colour(Token::Deck))
            .when(!self.disabled, |fill| fill.clickable(&self.theme))
            .child(trigger);
        let (state, options) = (self.state, self.options);
        // Taken while the menu is closed: an open one hands its focus to the list, and Escape could not undo a commit.
        let trigger_focus = window
            .use_keyed_state(("select-trigger", state.entity_id()), cx, |_, cx| {
                state.read(cx).focus_handle(cx)
            })
            .read(cx)
            .clone();
        // A filtered list takes typing into its filter row.
        let jumps = !filtered(options.len()) && !self.disabled;
        let caption = (self.layout == Layout::Stacked).then(|| {
            div()
                .text_size(px(f32::from(text::LABEL.size)))
                .line_height(px(f32::from(text::LABEL.line_height)))
                .text_color(colour(Token::Ink))
                .child(self.label)
        });
        let width = match self.layout {
            Layout::Stacked => None,
            Layout::Inline => Some(size::PICKER),
            Layout::Short => Some(size::SHORT_PICKER),
        };
        div()
            .flex()
            .flex_col()
            .gap(px(f32::from(space::S4)))
            .when_some(width, |select, width| {
                select.flex_none().w(px(f32::from(width)))
            })
            .children(caption)
            .child(ringed_field(trigger, focused.then(|| colour(Token::Focus))))
            .on_key_down(move |event: &KeyDownEvent, window, cx| {
                if jumps && trigger_focus.is_focused(window) {
                    type_to(&state, &options, &event.keystroke, window, cx);
                }
            })
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn a_filter_row_appears_past_ten_options() {
        let cases = [(2, false), (10, false), (11, true)];

        for (options, expected) in cases {
            assert_eq!(filtered(options), expected, "{options}");
        }
    }

    #[test]
    fn typing_jumps_to_the_next_option_with_that_start() {
        let options = ["Haiku", "Opus", "Sonnet", "Other"].map(SharedString::from);
        let cases = [
            (None, "s", Some(2)),
            (Some(1), "O", Some(3)),
            (Some(3), "o", Some(1)),
            (Some(0), "z", None),
            (Some(0), "h", None),
        ];

        for (selected, typed, expected) in cases {
            assert_eq!(
                jump(&options, selected, typed),
                expected,
                "{selected:?} {typed}"
            );
        }
    }
}
