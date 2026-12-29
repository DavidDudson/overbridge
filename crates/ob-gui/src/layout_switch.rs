//! The layout switch every diff header carries: unified, side by side or word diff.

use gpui::{App, Div, InteractiveElement as _, ParentElement as _, Window, div};
use ob_gui_api::Theme;
use ob_gui_api::control_ids::{
    ControlId, DIFF_LAYOUT_SPLIT, DIFF_LAYOUT_UNIFIED, DIFF_LAYOUT_WORDS,
};
use ob_gui_diff_gpui::{Command, Mode, Pick};

use crate::controls::segmented_control::SegmentedControl;
use crate::lucide::Lucide;

pub(super) const LAYOUTS: [(Mode, Lucide, &str); 3] = [
    (Mode::Inline, Lucide::Rows2, "Unified"),
    (Mode::Split, Lucide::Columns2, "Side by side"),
    (Mode::Words, Lucide::WholeWord, "Word diff"),
];

pub(super) const LAYOUT_CONTROLS: [ControlId; LAYOUTS.len()] =
    [DIFF_LAYOUT_UNIFIED, DIFF_LAYOUT_SPLIT, DIFF_LAYOUT_WORDS];

/// The segments show `mode`. A click leaves the keyboard where it is, so the diff keys still work.
pub(super) fn control(
    id: &'static str,
    mode: Mode,
    theme: &Theme,
    on_pick: impl Fn(Pick, &mut Window, &mut App) + 'static,
) -> Div {
    let shown = LAYOUTS
        .iter()
        .position(|(listed, ..)| *listed == mode)
        .unwrap_or(0);
    let segments = SegmentedControl::icons(
        id,
        LAYOUTS.map(|(_, icon, name)| (icon, name)),
        shown,
        theme,
    )
    .in_bar()
    .on_press(&LAYOUT_CONTROLS, move |index, window, cx| {
        if let Some((mode, ..)) = LAYOUTS.get(index) {
            on_pick(Pick::Command(Command::Layout(*mode)), window, cx);
        }
    });
    div()
        .debug_selector(move || id.to_owned())
        .capture_any_mouse_down(|_, window, _| window.prevent_default())
        .child(segments)
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use gpui::{
        Context, FocusHandle, IntoElement, Modifiers, Render, Styled as _, TestAppContext, px,
    };
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::kit;

    struct Harness {
        keys: FocusHandle,
        picks: Rc<RefCell<Vec<Pick>>>,
    }

    impl Render for Harness {
        fn render(&mut self, _: &mut Window, _: &mut Context<'_, Self>) -> impl IntoElement {
            let picks = Rc::clone(&self.picks);
            let switch = control(
                "switch",
                Mode::Inline,
                &Theme::darcula(),
                move |pick, _, _| {
                    picks.borrow_mut().push(pick);
                },
            );
            div()
                .child(div().track_focus(&self.keys))
                .child(div().flex().child(switch))
        }
    }

    #[gpui::test]
    fn a_click_on_any_segment_leaves_the_keyboard_where_it_was(cx: &mut TestAppContext) {
        cx.update(|cx| kit::init(&Theme::darcula(), cx));
        let picks = Rc::new(RefCell::new(Vec::new()));
        let seen = Rc::clone(&picks);
        let (view, cx) = cx.add_window_view(move |window, cx| {
            let keys = cx.focus_handle();
            window.focus(&keys, cx);
            Harness { keys, picks: seen }
        });
        cx.run_until_parked();
        let bounds = cx.debug_bounds("switch").expect("a switch");

        let inside = bounds.dilate(px(-4.));
        let held = [inside.left_center(), inside.center()].map(|at| {
            cx.simulate_click(at, Modifiers::default());
            cx.run_until_parked();
            cx.update(|window, cx| view.read(cx).keys.is_focused(window))
        });

        assert_eq!((held, picks.borrow().len()), ([true, true], 1));
    }
}
