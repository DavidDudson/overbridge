//! A list of short texts: each with a button that takes it out, and a field that adds one.

use std::rc::Rc;

use gpui::{
    App, Div, ElementId, Entity, IntoElement, ParentElement as _, RenderOnce, SharedString,
    Styled as _, Window, div, px,
};
use gpui_component::input::InputState;
use ob_gui_api::control_ids::ControlId;
use ob_gui_api::metrics::{space, text};
use ob_gui_api::{Theme, Token};

use super::bound_input::bound_input;
use super::button::Button;
use super::icon_button::IconButton;
use super::paint;
use super::text_field::TextField;
use crate::lucide::Lucide;

type OnChange = Rc<dyn Fn(Vec<String>, &mut Window, &mut App)>;

/// The list without the item at `index`.
fn without(items: &[String], index: usize) -> Vec<String> {
    items
        .iter()
        .enumerate()
        .filter(|(at, _)| *at != index)
        .map(|(_, item)| item.clone())
        .collect()
}

/// The list with `typed` at its end; None when there is nothing new to add.
fn with(items: &[String], typed: &str) -> Option<Vec<String>> {
    let typed = typed.trim();

    (!typed.is_empty() && !items.iter().any(|item| item == typed))
        .then(|| items.iter().cloned().chain([typed.to_owned()]).collect())
}

#[derive(IntoElement)]
pub(crate) struct ListField {
    id: SharedString,
    items: Vec<String>,
    theme: Theme,
    disabled: bool,
    on_change: Option<([ControlId; 2], OnChange)>,
}

impl ListField {
    pub(crate) fn new(id: impl Into<SharedString>, items: Vec<String>, theme: &Theme) -> Self {
        Self {
            id: id.into(),
            items,
            theme: theme.clone(),
            disabled: false,
            on_change: None,
        }
    }

    pub(crate) const fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// The controls are add, then remove; the handler takes the whole new list.
    pub(crate) fn on_press(
        mut self,
        controls: [ControlId; 2],
        handler: impl Fn(Vec<String>, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_change = Some((controls, Rc::new(handler)));
        self
    }

    fn row(&self, id: &ElementId, index: usize, item: &str) -> Div {
        let remove = IconButton::new(
            (id.clone(), index.to_string()),
            Lucide::Trash2,
            "Remove",
            &self.theme,
        )
        .disabled(self.disabled);
        let remove = match self.on_change.clone() {
            Some(([_, control], handler)) => {
                let next = without(&self.items, index);
                remove.on_press(control, move |_, window, cx| {
                    handler(next.clone(), window, cx);
                })
            }
            None => remove,
        };

        div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(f32::from(space::S8)))
            .child(
                div()
                    .text_size(px(f32::from(text::LABEL.size)))
                    .text_color(paint(&self.theme, Some(Token::Ink)))
                    .child(SharedString::from(item.to_owned())),
            )
            .child(remove)
    }

    fn add(&self, id: &ElementId, input: &Entity<InputState>) -> Button {
        let add = Button::new((id.clone(), "press"), "Add", &self.theme).disabled(self.disabled);
        let Some(([control, _], handler)) = self.on_change.clone() else {
            return add;
        };
        let (items, input) = (self.items.clone(), input.clone());

        add.on_press(control, move |_, window, cx| {
            let Some(next) = with(&items, &input.read(cx).value()) else {
                return;
            };
            input.update(cx, |input, cx| input.set_value("", window, cx));
            handler(next, window, cx);
        })
    }
}

impl RenderOnce for ListField {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let id = ElementId::from(self.id.clone());
        let input = bound_input(
            (id.clone(), "add"),
            SharedString::default(),
            |_, _, _| {},
            window,
            cx,
        );
        let rows = self
            .items
            .iter()
            .enumerate()
            .map(|(index, item)| self.row(&id, index, item));
        let add = self.add(&id, &input);

        div()
            .flex()
            .flex_col()
            .gap(px(f32::from(space::S4)))
            .children(rows)
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap(px(f32::from(space::S8)))
                    .child(
                        div().flex_1().child(
                            TextField::new(&input, "", &self.theme)
                                .bare()
                                .disabled(self.disabled),
                        ),
                    )
                    .child(add),
            )
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn adding_skips_blanks_and_repeats_and_removing_takes_one() {
        let items = ["a".to_owned(), "b".to_owned()];

        assert_eq!(
            (
                with(&items, " c "),
                with(&items, "a"),
                with(&items, "  "),
                without(&items, 0)
            ),
            (
                Some(vec!["a".to_owned(), "b".to_owned(), "c".to_owned()]),
                None,
                None,
                vec!["b".to_owned()]
            )
        );
    }
}
