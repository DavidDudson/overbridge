//! The diff's header: its controls and menu, and the view choices every diff pane shares.

use gpui::{InteractiveElement as _, IntoElement as _, ParentElement as _, div};
use std::rc::Rc;

use ob_gui_api::Theme;
use ob_gui_api::control_ids::{
    ControlId, DIFF_CHURN, DIFF_CONTEXT, DIFF_EXPAND_ALL, DIFF_FOLD_ALL, DIFF_FOLLOW,
    DIFF_ITEM_NAMES, DIFF_NEWER_EDIT, DIFF_NEWER_TURN, DIFF_OLDER_EDIT, DIFF_OLDER_TURN,
    DIFF_RELOAD, DIFF_SINCE_VIEW, DIFF_THREADS, DIFF_VIEWED,
};
use ob_gui_diff_gpui::{Command, DiffPane, DiffPrefs, OnPick, Pick};

use super::layout_switch;
use crate::controls::button::{Button, Variant};
use crate::controls::view_header::{Control, button_width};
use crate::overlays::context_menu::{Entry, Item};

/// Three icon segments in the bar.
const LAYOUT_WIDTH: f32 = 100.0;

#[derive(Default)]
pub(super) struct DiffHeader {
    pub(super) prefs: DiffPrefs,
}

impl DiffHeader {
    pub(super) const fn new(prefs: DiffPrefs) -> Self {
        Self { prefs }
    }
}

fn picks(item: Item, control: ControlId, on_pick: &OnPick, command: Command) -> Entry {
    let on_pick = Rc::clone(on_pick);
    Entry::Item(item.on_press(control, move |window, cx| {
        on_pick(Pick::Command(command), window, cx);
    }))
}

/// The three layouts, side by side in the row and as entries in the menu.
fn layout_control(id: &'static str, pane: &DiffPane, theme: &Theme, on_pick: &OnPick) -> Control {
    let mode = pane.state().mode();
    let entries = layout_switch::LAYOUTS
        .iter()
        .zip(layout_switch::LAYOUT_CONTROLS)
        .map(|(&(listed, _, name), control)| {
            let item = Item::new(name).checked(listed == mode);
            picks(item, control, on_pick, Command::Layout(listed))
        })
        .collect();
    let select = Rc::clone(on_pick);
    let switch = layout_switch::control(id, mode, theme, move |pick, window, cx| {
        select(pick, window, cx);
    });
    Control {
        width: LAYOUT_WIDTH,
        inline: switch.into_any_element(),
        entries,
    }
}

/// Shows or hides what the diff hid; off with nothing to show.
fn churn_control(pane: &DiffPane, theme: &Theme, on_pick: &OnPick) -> Control {
    let everything = pane.state().everything();
    let churn = pane.state().churn();
    let empty = churn == 0 && !everything;
    let label = format!("Churn {churn}");
    let click = Rc::clone(on_pick);
    let button = Button::new("diff-churn", label.clone(), theme)
        .in_bar()
        .variant(if everything {
            Variant::Secondary
        } else {
            Variant::Ghost
        })
        .disabled(empty)
        .on_press(DIFF_CHURN, move |_, window, cx| {
            click(Pick::Command(Command::ToggleEverything), window, cx);
        });
    let item = Item::new(label.clone()).checked(everything);
    let entry = if empty {
        Entry::Item(item.disabled("Nothing is hidden"))
    } else {
        picks(item, DIFF_CHURN, on_pick, Command::ToggleEverything)
    };
    Control {
        width: button_width(&label),
        inline: div()
            .debug_selector(|| "diff-churn".to_owned())
            .child(button)
            .into_any_element(),
        entries: vec![entry],
    }
}

/// Marks what is at the cursor viewed, and narrows the diff to what is not.
fn viewed_controls(pane: &DiffPane, theme: &Theme, on_pick: &OnPick) -> [Control; 2] {
    let since = pane.state().since_view();
    let count = pane.state().viewed_count();
    let narrowed = if since {
        format!("Since last view \u{b7} {count} viewed hidden")
    } else {
        "Since last view".to_owned()
    };
    let control = |id, selector: &'static str, label: String, command, on: bool| {
        let click = Rc::clone(on_pick);
        let button = Button::new(selector, label.clone(), theme)
            .in_bar()
            .variant(if on {
                Variant::Secondary
            } else {
                Variant::Ghost
            })
            .on_press(id, move |_, window, cx| {
                click(Pick::Command(command), window, cx);
            });
        Control {
            width: button_width(&label),
            inline: div()
                .debug_selector(move || selector.to_owned())
                .child(button)
                .into_any_element(),
            entries: vec![picks(Item::new(label).checked(on), id, on_pick, command)],
        }
    };
    [
        control(
            DIFF_VIEWED,
            "diff-viewed",
            "Viewed".to_owned(),
            Command::Viewed,
            false,
        ),
        control(
            DIFF_SINCE_VIEW,
            "diff-since-view",
            narrowed,
            Command::SinceView,
            since,
        ),
    ]
}

/// Churn, the layout, then the context width while there is one to change.
pub(super) fn view_controls(
    layout_id: &'static str,
    pane: &DiffPane,
    theme: &Theme,
    on_pick: &OnPick,
) -> Vec<Control> {
    let everything = pane.state().everything();
    let view = churn_control(pane, theme, on_pick);
    let context = pane.context_lines().filter(|_| !everything).map(|lines| {
        let label = format!("Context {lines}");
        let click = Rc::clone(on_pick);
        let button = Button::new("diff-context", label.clone(), theme)
            .in_bar()
            .variant(Variant::Ghost)
            .on_press(DIFF_CONTEXT, move |_, window, cx| {
                click(Pick::Command(Command::ToggleRelaxed), window, cx);
            });
        let item = Item::new(label.clone()).checked(pane.state().relaxed());
        Control {
            width: button_width(&label),
            inline: div()
                .debug_selector(|| "diff-context".to_owned())
                .child(button)
                .into_any_element(),
            entries: vec![picks(item, DIFF_CONTEXT, on_pick, Command::ToggleRelaxed)],
        }
    });
    let layout = layout_control(layout_id, pane, theme, on_pick);
    let names = names_control(pane, theme, on_pick);
    let viewed = pane
        .state()
        .keeps_viewed()
        .then(|| viewed_controls(pane, theme, on_pick));
    viewed
        .into_iter()
        .flatten()
        .chain([view, layout])
        .chain(context)
        .chain([names])
        .collect()
}

/// Shows or hides the changed items list and hunk names.
fn names_control(pane: &DiffPane, theme: &Theme, on_pick: &OnPick) -> Control {
    let label = "Item names";
    let shown = pane.state().item_names();
    let click = Rc::clone(on_pick);
    let button = Button::new("diff-item-names", label, theme)
        .in_bar()
        .variant(if shown {
            Variant::Secondary
        } else {
            Variant::Ghost
        })
        .on_press(DIFF_ITEM_NAMES, move |_, window, cx| {
            click(Pick::Command(Command::ItemNames), window, cx);
        });
    Control {
        width: button_width(label),
        inline: div()
            .debug_selector(|| "diff-item-names".to_owned())
            .child(button)
            .into_any_element(),
        entries: vec![picks(
            Item::new(label).checked(shown),
            DIFF_ITEM_NAMES,
            on_pick,
            Command::ItemNames,
        )],
    }
}

/// The settings used less, always in the menu.
pub(super) fn menu_entries(pane: &DiffPane, on_pick: &OnPick) -> Vec<Entry> {
    let step =
        |label: &'static str, control, command| picks(Item::new(label), control, on_pick, command);
    let history = (!pane.is_read_only()).then(|| {
        [
            step("Refresh", DIFF_RELOAD, Command::Reload),
            Entry::Separator,
            step("Older turn", DIFF_OLDER_TURN, Command::OlderTurn),
            step("Newer turn", DIFF_NEWER_TURN, Command::NewerTurn),
            step("Older edit", DIFF_OLDER_EDIT, Command::OlderEdit),
            step("Newer edit", DIFF_NEWER_EDIT, Command::NewerEdit),
            Entry::Separator,
            picks(
                Item::new("Follow edits").checked(pane.following()),
                DIFF_FOLLOW,
                on_pick,
                Command::Follow,
            ),
        ]
    });
    let threads = Item::new("Show threads").checked(!pane.state().threads_hidden());
    history
        .into_iter()
        .flatten()
        .chain([
            picks(threads, DIFF_THREADS, on_pick, Command::Threads),
            Entry::Separator,
            step("Fold all", DIFF_FOLD_ALL, Command::FoldAll),
            step("Expand all", DIFF_EXPAND_ALL, Command::ExpandAll),
        ])
        .collect()
}
