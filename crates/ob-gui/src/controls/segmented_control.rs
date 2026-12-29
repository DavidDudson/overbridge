//! Two to four views of the same content.

use std::rc::Rc;

use gpui::{
    App, ElementId, InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _,
    RenderOnce, SharedString, Styled as _, Window, div, px,
};
use gpui_component::Icon;
use gpui_component::button::{Toggle, ToggleGroup};
use ob_gui_api::control_ids::ControlId;
use ob_gui_api::metrics::{radius, size, space, text};
use ob_gui_api::{Theme, Token};

use super::{focus_within, paint, ringed};
use crate::click_log;
use crate::lucide::Lucide;

type OnSelect = Rc<dyn Fn(usize, &mut Window, &mut App)>;

/// On each side.
const OUTLINE: u16 = 1;

/// None at an end, or for another key.
fn step(selected: usize, count: usize, key: &str) -> Option<usize> {
    match key {
        "left" => selected.checked_sub(1),
        "right" => selected.checked_add(1).filter(|next| *next < count),
        _ => None,
    }
}

enum Segment {
    Text(SharedString),
    /// The name is the tooltip.
    Icon(Lucide, SharedString),
}

/// A click on the selected one only turns it off, which changes nothing.
fn picked(states: &[bool], selected: usize) -> Option<usize> {
    states
        .iter()
        .enumerate()
        .find_map(|(index, on)| (*on && index != selected).then_some(index))
}

#[derive(IntoElement)]
pub(crate) struct SegmentedControl {
    id: SharedString,
    options: Vec<Segment>,
    selected: usize,
    theme: Theme,
    show_focus: bool,
    bar: bool,
    on_select: Option<OnSelect>,
}

impl SegmentedControl {
    /// Two to four `options`; five or more take a select.
    pub(crate) fn new(
        id: impl Into<SharedString>,
        options: impl IntoIterator<Item = impl Into<SharedString>>,
        selected: usize,
        theme: &Theme,
    ) -> Self {
        let options = options.into_iter().map(|label| Segment::Text(label.into()));
        Self::of(id, options.collect(), selected, theme)
    }

    /// Icon segments, each with a name.
    pub(crate) fn icons(
        id: impl Into<SharedString>,
        options: impl IntoIterator<Item = (Lucide, &'static str)>,
        selected: usize,
        theme: &Theme,
    ) -> Self {
        let options = options
            .into_iter()
            .map(|(icon, name)| Segment::Icon(icon, name.into()));
        Self::of(id, options.collect(), selected, theme)
    }

    fn of(
        id: impl Into<SharedString>,
        options: Vec<Segment>,
        selected: usize,
        theme: &Theme,
    ) -> Self {
        Self {
            id: id.into(),
            options,
            selected,
            theme: theme.clone(),
            show_focus: false,
            bar: false,
            on_select: None,
        }
    }

    pub(crate) const fn in_bar(mut self) -> Self {
        self.bar = true;
        self
    }

    /// For the gallery.
    pub(crate) const fn show_focus(mut self, show: bool) -> Self {
        self.show_focus = show;
        self
    }

    /// `controls` name the segments, in their order.
    pub(crate) fn on_press(
        mut self,
        controls: &[ControlId],
        handler: impl Fn(usize, &mut Window, &mut App) + 'static,
    ) -> Self {
        let controls = controls.to_vec();
        self.on_select = Some(Rc::new(move |index, window, cx| {
            if let Some(&control) = controls.get(index) {
                click_log::record(control, window, cx);
            }
            handler(index, window, cx);
        }));
        self
    }
}

impl RenderOnce for SegmentedControl {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (focus, focused) = focus_within(ElementId::from(self.id.clone()), window, cx);
        let colour = |token| paint(&self.theme, Some(token));
        let (selected, count) = (self.selected, self.options.len());
        let (control, pad) = if self.bar {
            (size::CONTROL_BAR, space::S12)
        } else {
            (size::CONTROL, space::S16)
        };
        let height = px(f32::from(control.saturating_sub(2 * OUTLINE)));
        let items = self
            .options
            .into_iter()
            .enumerate()
            .map(|(index, segment)| {
                let on = index == selected;
                let (fill, ink) = if on {
                    (Token::Selected, Token::InkBright)
                } else {
                    (Token::Deck, Token::Ink)
                };
                let toggle = match segment {
                    Segment::Text(label) => Toggle::new(index).label(label),
                    Segment::Icon(icon, name) => {
                        Toggle::new(index).icon(Icon::new(icon)).tooltip(name)
                    }
                };
                toggle
                    .checked(on)
                    .h(height)
                    .px(px(f32::from(pad)))
                    .rounded_none()
                    .text_size(px(f32::from(text::LABEL.size)))
                    .bg(colour(fill))
                    .text_color(colour(ink))
                    .cursor_pointer()
            });
        let group = ToggleGroup::new(self.id)
            .segmented()
            .single()
            .children(items);
        let group = match self.on_select.clone() {
            Some(handler) => group.on_click(move |states, window, cx| {
                if let Some(index) = picked(states, selected) {
                    handler(index, window, cx);
                }
            }),
            None => group,
        };
        let outline = div()
            .flex()
            .rounded(px(f32::from(radius::CONTROL)))
            .border(px(f32::from(OUTLINE)))
            .border_color(colour(Token::Edge))
            .overflow_hidden()
            .child(group);
        let ring = (self.show_focus || focused).then(|| colour(Token::Focus));
        let on_select = self.on_select;
        ringed(outline, ring).track_focus(&focus).on_key_down(
            move |event: &KeyDownEvent, window, cx| {
                arrow(event, (selected, count), on_select.as_ref(), window, cx);
            },
        )
    }
}

fn arrow(
    event: &KeyDownEvent,
    (selected, count): (usize, usize),
    on_select: Option<&OnSelect>,
    window: &mut Window,
    cx: &mut App,
) {
    let key = event.keystroke.key.as_str();
    let next = step(selected, count, key).filter(|_| !event.keystroke.modifiers.modified());
    let (Some(handler), Some(index)) = (on_select, next) else {
        return;
    };
    cx.stop_propagation();
    // Focus goes with the selection, or Space on the old segment would select it again.
    if key == "left" {
        window.focus_prev(cx);
    } else {
        window.focus_next(cx);
    }
    handler(index, window, cx);
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn left_and_right_move_the_selection_and_stop_at_the_ends() {
        let cases = [
            (0, "right", Some(1)),
            (1, "left", Some(0)),
            (0, "left", None),
            (2, "right", None),
            (1, "up", None),
        ];

        for (selected, key, next) in cases {
            assert_eq!(step(selected, 3, key), next, "{selected} {key}");
        }
    }

    #[test]
    fn a_click_picks_the_other_segment_and_the_selected_one_stays() {
        let cases: [(&[bool], Option<usize>); 3] = [
            (&[true, true, false], Some(1)),
            (&[false, false, false], None),
            (&[true, false, false], None),
        ];

        for (states, expected) in cases {
            assert_eq!(picked(states, 0), expected, "{states:?}");
        }
    }
}
