//! The one-row header of a view: controls in the order they matter, with those that do not fit moved
//! into the menu behind its last button.

use std::rc::Rc;

use gpui::{
    AnyElement, App, Div, ElementId, InteractiveElement as _, IntoElement as _, ParentElement as _,
    Styled as _, Window, div, px, rgb,
};
use ob_gui_api::control_ids::ControlId;
use ob_gui_api::metrics::{size, space};
use ob_gui_api::{Theme, Token};

use crate::controls::button::{Button, Variant};
use crate::controls::segmented_control::SegmentedControl;
use crate::overlays::context_menu::{Entry, Item};

/// Wider than the label face draws on average, so a control judged to fit is never cut.
const CHAR: f32 = 7.5;
/// Padding and border round a button's or a segment's label.
const BUTTON_PAD: f32 = 24.0;
const SEGMENT_PAD: f32 = 24.0;

fn label_width(label: &str) -> f32 {
    CHAR * f32::from(u16::try_from(label.chars().count()).unwrap_or(u16::MAX))
}

pub(crate) fn button_width(label: &str) -> f32 {
    label_width(label) + BUTTON_PAD
}

pub(crate) fn segments_width<S: AsRef<str>>(labels: &[S]) -> f32 {
    labels
        .iter()
        .map(|label| label_width(label.as_ref()) + SEGMENT_PAD)
        .sum()
}

/// How many of the leading `widths` fit `room`, each with the gap after it.
fn fit(room: f32, widths: &[f32]) -> usize {
    let gap = f32::from(space::S8);
    widths
        .iter()
        .scan(0.0, |used, width| {
            *used += width + gap;
            Some(*used)
        })
        .take_while(|used| *used <= room)
        .count()
}

pub(crate) struct Control {
    pub(crate) width: f32,
    pub(crate) inline: AnyElement,
    /// What the menu lists in its place when it does not fit.
    pub(crate) entries: Vec<Entry>,
}

pub(crate) type OnChoice = Rc<dyn Fn(usize, &mut Window, &mut App)>;
pub(crate) type OnPress = Rc<dyn Fn(&mut Window, &mut App)>;

/// A menu entry that presses, ticked when it toggles something that is on.
pub(crate) fn press_entry(
    label: &str,
    on: Option<bool>,
    control: ControlId,
    on_press: &OnPress,
) -> Entry {
    let press = Rc::clone(on_press);
    let item = Item::new(label.to_owned()).on_press(control, move |window, cx| press(window, cx));
    Entry::Item(match on {
        Some(on) => item.checked(on),
        None => item,
    })
}

impl Control {
    /// A button in the row, filled while what it toggles is on.
    pub(crate) fn button(
        (id, control): (impl Into<ElementId>, ControlId),
        label: String,
        on: Option<bool>,
        theme: &Theme,
        on_press: &OnPress,
    ) -> Self {
        let press = Rc::clone(on_press);
        let variant = if on == Some(true) {
            Variant::Secondary
        } else {
            Variant::Ghost
        };
        let entries = vec![press_entry(&label, on, control, on_press)];
        let width = button_width(&label);
        let button = Button::new(id, label, theme)
            .variant(variant)
            .in_bar()
            .on_press(control, move |_, window, cx| press(window, cx));
        Self {
            width,
            inline: button.into_any_element(),
            entries,
        }
    }

    /// A segmented control in the row, and its choices as entries in the menu.
    pub(crate) fn choice<const N: usize>(
        (id, controls): (&'static str, &[ControlId; N]),
        labels: &[&'static str; N],
        selected: usize,
        theme: &Theme,
        on_select: &OnChoice,
    ) -> Self {
        let entries = labels
            .iter()
            .zip(controls)
            .enumerate()
            .map(|(at, (label, &control))| {
                let pick = Rc::clone(on_select);
                let item = Item::new(*label).checked(at == selected);
                Entry::Item(item.on_press(control, move |window, cx| pick(at, window, cx)))
            })
            .collect();
        let select = Rc::clone(on_select);
        let switch = SegmentedControl::new(id, labels.iter().copied(), selected, theme)
            .in_bar()
            .on_press(controls, move |at, window, cx| select(at, window, cx));
        Self {
            width: segments_width(labels),
            inline: switch.into_any_element(),
            entries,
        }
    }
}

#[derive(Default)]
pub(crate) struct ViewHeader {
    pub(crate) controls: Vec<Control>,
    /// Listed in the menu at any width.
    pub(crate) menu: Vec<Entry>,
    /// Takes the room left, cut short when there is too little.
    pub(crate) hint: Option<String>,
    /// The hint answers what was just pressed, so controls give it room.
    pub(crate) keep_hint: bool,
    /// Always drawn, ahead of the menu button, with its width.
    pub(crate) end: Vec<(f32, AnyElement)>,
}

impl ViewHeader {
    /// `more` draws the menu button over the entries it opens, and is not called with none.
    pub(crate) fn draw(
        self,
        theme: &Theme,
        width: f32,
        more: impl FnOnce(Vec<Entry>) -> AnyElement,
    ) -> Div {
        let gap = f32::from(space::S8);
        let ends: f32 = self.end.iter().map(|(width, _)| width + gap).sum();
        let kept: f32 = self
            .hint
            .iter()
            .filter(|_| self.keep_hint)
            .map(|hint| label_width(hint) + gap)
            .sum();
        let room = gap.mul_add(-2.0, width) - f32::from(size::CONTROL_BAR) - ends - kept;
        let widths: Vec<f32> = self.controls.iter().map(|control| control.width).collect();
        let shown = fit(room, &widths);
        let mut controls = self.controls;
        let overflow = controls.split_off(shown);
        let mut entries: Vec<Entry> = overflow
            .into_iter()
            .flat_map(|control| control.entries)
            .collect();
        if !entries.is_empty() && !self.menu.is_empty() {
            entries.push(Entry::Separator);
        }
        entries.extend(self.menu);

        div()
            .debug_selector(|| "view-header".to_owned())
            .flex()
            .flex_row()
            .flex_none()
            .items_center()
            .overflow_hidden()
            .whitespace_nowrap()
            .px(px(gap))
            .h(px(f32::from(size::PANE_HEADER)))
            .border_b_1()
            .border_color(rgb(theme.color(Token::Line).hex()))
            // The controls give way first, so a width judged short never pushes the menu off the row.
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_1()
                    .items_center()
                    .min_w_0()
                    .overflow_hidden()
                    .children(
                        controls
                            .into_iter()
                            .map(|control| div().flex_none().mr(px(gap)).child(control.inline)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(rgb(theme.color(Token::InkMuted).hex()))
                            .children(self.hint),
                    ),
            )
            .children(
                self.end
                    .into_iter()
                    .map(|(_, element)| div().flex_none().mr(px(gap)).child(element)),
            )
            .children((!entries.is_empty()).then(|| more(entries)))
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn leading_controls_stay_while_they_and_their_gaps_fit() {
        let widths = [100.0, 50.0, 10.0];
        let cases = [(184.0, 3), (183.0, 2), (166.0, 2), (108.0, 1), (107.0, 0)];

        for (room, expected) in cases {
            assert_eq!(fit(room, &widths), expected, "{room}");
        }
    }
}
