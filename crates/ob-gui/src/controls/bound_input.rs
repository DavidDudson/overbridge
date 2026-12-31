//! A text input that follows a value held outside it, and reports what is typed.

use std::rc::Rc;

use gpui::{App, AppContext as _, ElementId, Entity, SharedString, Subscription, Window};
use gpui_component::input::{InputEvent, InputState};

type OnType = Rc<dyn Fn(&str, &mut Window, &mut App)>;

struct Bound {
    input: Entity<InputState>,
    given: SharedString,
    on_type: OnType,
    _typed: Subscription,
}

/// Whether the field already reads as `value`, so a number being typed as `07` is not rewritten under the cursor.
fn reads_as(text: &str, value: &str) -> bool {
    text == value
        || value
            .parse::<u64>()
            .is_ok_and(|number| text.trim().parse() == Ok(number))
}

/// The input kept under `id`, showing `value`; `on_type` hears what the user types, never what `value` sets.
pub(crate) fn bound_input(
    id: impl Into<ElementId>,
    value: SharedString,
    on_type: impl Fn(&str, &mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) -> Entity<InputState> {
    hinted_input(id, (value, SharedString::default()), on_type, window, cx)
}

/// A [`bound_input`] that shows `hint` while empty.
pub(crate) fn hinted_input(
    id: impl Into<ElementId>,
    (value, hint): (SharedString, SharedString),
    on_type: impl Fn(&str, &mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) -> Entity<InputState> {
    let first = value.clone();
    let bound = window.use_keyed_state(id.into(), cx, |window, cx| {
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(hint)
                .default_value(first.clone())
        });
        let typed = cx.subscribe_in(
            &input,
            window,
            |bound: &mut Bound, input, event, window, cx| {
                if matches!(event, InputEvent::Change) {
                    let text = input.read(cx).value();
                    let on_type = Rc::clone(&bound.on_type);
                    on_type(&text, window, cx);
                }
            },
        );

        Bound {
            input,
            given: first,
            on_type: Rc::new(|_, _, _| {}),
            _typed: typed,
        }
    });

    let input = bound.update(cx, |bound, _| {
        bound.on_type = Rc::new(on_type);
        bound.input.clone()
    });
    if bound.read(cx).given != value {
        bound.update(cx, |bound, _| bound.given = value.clone());
        if !reads_as(&input.read(cx).value(), &value) {
            input.update(cx, |input, cx| input.set_value(value, window, cx));
        }
    }

    input
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn a_field_is_rewritten_only_when_it_says_something_else() {
        let cases = [("07", "7"), ("abc", "abc"), ("7", "8"), ("", "7")];

        assert_eq!(
            cases.map(|(text, value)| reads_as(text, value)),
            [true, true, false, false]
        );
    }
}
