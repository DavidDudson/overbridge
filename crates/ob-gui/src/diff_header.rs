//! The diff's header: its controls and menu, and the view choices every diff pane shares.

use gpui::{InteractiveElement as _, IntoElement as _, ParentElement as _, div};
use std::rc::Rc;

use ob_gui_api::Theme;
use ob_gui_api::control_ids::{
    ControlId, DIFF_CHURN, DIFF_CONTEXT, DIFF_EXPAND_ALL, DIFF_FOLD_ALL, DIFF_FOLLOW,
    DIFF_HIGHLIGHT_CHARACTERS, DIFF_HIGHLIGHT_WORDS, DIFF_ITEM_NAMES, DIFF_MATTERS,
    DIFF_NEWER_EDIT, DIFF_NEWER_TURN, DIFF_OLDER_EDIT, DIFF_OLDER_TURN, DIFF_RELOAD,
    DIFF_SIGNATURES_CHANGED, DIFF_SIGNATURES_OFF, DIFF_SIGNATURES_ON, DIFF_SINCE_VIEW,
    DIFF_THREADS, DIFF_VIEWED,
};
use ob_gui_diff_gpui::{Command, DiffPane, DiffPrefs, Highlight, OnPick, Pick, Signatures};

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

/// Leaves out what an agent judged routine, and counts it; off with nothing judged routine or everything drawn.
fn matters_control(pane: &DiffPane, theme: &Theme, on_pick: &OnPick) -> Control {
    let state = pane.state();
    let on = state.matters() && !state.everything();
    let routine = state.routine_count();
    let refused = match (state.everything(), routine) {
        (true, _) => Some("Not while everything is shown"),
        (false, 0) if !on => Some("Nothing is judged routine"),
        _ => None,
    };
    let label = if on {
        format!("Matters \u{b7} {routine} hidden")
    } else {
        "Matters".to_owned()
    };
    let click = Rc::clone(on_pick);
    let button = Button::new("diff-matters", label.clone(), theme)
        .in_bar()
        .variant(if on {
            Variant::Secondary
        } else {
            Variant::Ghost
        })
        .disabled(refused.is_some())
        .on_press(DIFF_MATTERS, move |_, window, cx| {
            click(Pick::Command(Command::ToggleMatters), window, cx);
        });
    let item = Item::new(label.clone()).checked(on);
    let entry = match refused {
        Some(why) => Entry::Item(item.disabled(why)),
        None => picks(item, DIFF_MATTERS, on_pick, Command::ToggleMatters),
    };
    Control {
        width: button_width(&label),
        inline: div()
            .debug_selector(|| "diff-matters".to_owned())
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

/// The viewed marks where they are kept, churn, the layout, then what matters.
pub(super) fn view_controls(
    layout_id: &'static str,
    pane: &DiffPane,
    theme: &Theme,
    on_pick: &OnPick,
) -> Vec<Control> {
    let viewed = pane
        .state()
        .keeps_viewed()
        .then(|| viewed_controls(pane, theme, on_pick));
    viewed
        .into_iter()
        .flatten()
        .chain([
            churn_control(pane, theme, on_pick),
            layout_control(layout_id, pane, theme, on_pick),
            matters_control(pane, theme, on_pick),
        ])
        .collect()
}

/// One entry per choice of signature lines; none while everything is drawn.
fn signature_entries(pane: &DiffPane, on_pick: &OnPick) -> impl Iterator<Item = Entry> {
    let chosen = pane.state().signatures();
    Signatures::ALL
        .into_iter()
        .filter(|_| !pane.state().everything())
        .map(move |listed| {
            let (name, control) = match listed {
                Signatures::On => ("Signatures: all", DIFF_SIGNATURES_ON),
                Signatures::Changed => ("Signatures: changed only", DIFF_SIGNATURES_CHANGED),
                Signatures::Off => ("Signatures: none", DIFF_SIGNATURES_OFF),
            };
            let item = Item::new(name).checked(listed == chosen);
            picks(item, control, on_pick, Command::Signatures(listed))
        })
}

fn highlight_entries(pane: &DiffPane, on_pick: &OnPick) -> impl Iterator<Item = Entry> {
    let chosen = pane.state().highlight();
    Highlight::ALL.into_iter().map(move |listed| {
        let (name, control) = match listed {
            Highlight::Characters => ("Highlight: characters", DIFF_HIGHLIGHT_CHARACTERS),
            Highlight::Words => ("Highlight: words", DIFF_HIGHLIGHT_WORDS),
        };
        let item = Item::new(name).checked(listed == chosen);
        picks(item, control, on_pick, Command::Highlight(listed))
    })
}

/// The context width while there is one to change, the signature lines, the highlight, then the item names.
fn shown_entries(pane: &DiffPane, on_pick: &OnPick) -> impl Iterator<Item = Entry> {
    let everything = pane.state().everything();
    let context = pane.context_lines().filter(|_| !everything).map(|lines| {
        let item = Item::new(format!("Context {lines}")).checked(pane.state().relaxed());
        picks(item, DIFF_CONTEXT, on_pick, Command::ToggleRelaxed)
    });
    let names = Item::new("Item names").checked(pane.state().item_names());
    context
        .into_iter()
        .chain(signature_entries(pane, on_pick))
        .chain(highlight_entries(pane, on_pick))
        .chain([picks(names, DIFF_ITEM_NAMES, on_pick, Command::ItemNames)])
}

/// Always in the menu: the `scopes` the host switches between, then the settings used less.
pub(super) fn menu_entries(pane: &DiffPane, on_pick: &OnPick, scopes: Vec<Entry>) -> Vec<Entry> {
    let separator = (!scopes.is_empty()).then_some(Entry::Separator);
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
    scopes
        .into_iter()
        .chain(separator)
        .chain(shown_entries(pane, on_pick))
        .chain([Entry::Separator])
        .chain(history.into_iter().flatten())
        .chain([
            picks(threads, DIFF_THREADS, on_pick, Command::Threads),
            Entry::Separator,
            step("Fold all", DIFF_FOLD_ALL, Command::FoldAll),
            step("Expand all", DIFF_EXPAND_ALL, Command::ExpandAll),
        ])
        .collect()
}
