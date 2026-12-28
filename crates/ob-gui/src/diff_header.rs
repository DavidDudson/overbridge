//! The diff's header: its controls and menu, and the view choices every diff pane shares.

use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement as _, ParentElement as _,
    Styled as _, Window, div,
};
use std::rc::Rc;

use ob_gui_api::Theme;
use ob_gui_diff_gpui::{Command, DiffPane, DiffPrefs, OnPick, Pick};

use super::{Shell, layout_switch};
use crate::controls::button::{Button, Variant};
use crate::controls::icon_button::IconButton;
use crate::controls::view_header::{Control, button_width};
use crate::lucide::Lucide;
use crate::overlays::context_menu::{Dropped, Entry, Item};

/// Three icon segments in the bar.
const LAYOUT_WIDTH: f32 = 100.0;

#[derive(Default)]
pub(super) struct DiffHeader {
    pub(super) prefs: DiffPrefs,
    /// The room a diff drawn as the pane has, read each frame.
    pub(super) pane_width: f32,
    /// The menu and the header it hangs from.
    open: Option<(String, Dropped)>,
    was_open: bool,
}

impl DiffHeader {
    pub(super) fn new(prefs: DiffPrefs) -> Self {
        Self {
            prefs,
            ..Self::default()
        }
    }
}

fn picks(item: Item, on_pick: &OnPick, command: Command) -> Entry {
    let on_pick = Rc::clone(on_pick);
    Entry::Item(item.on_click(move |window, cx| on_pick(Pick::Command(command), window, cx)))
}

/// The three layouts, side by side in the row and as entries in the menu.
fn layout_control(id: &'static str, pane: &DiffPane, theme: &Theme, on_pick: &OnPick) -> Control {
    let mode = pane.state().mode();
    let entries = layout_switch::LAYOUTS
        .iter()
        .map(|&(listed, _, name)| {
            let item = Item::new(name).checked(listed == mode);
            picks(item, on_pick, Command::Layout(listed))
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
        .on_click(move |_, window, cx| {
            click(Pick::Command(Command::ToggleEverything), window, cx);
        });
    let item = Item::new(label.clone()).checked(everything);
    let entry = if empty {
        Entry::Item(item.disabled("Nothing is hidden"))
    } else {
        picks(item, on_pick, Command::ToggleEverything)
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
            .on_click(move |_, window, cx| {
                click(Pick::Command(Command::ToggleRelaxed), window, cx);
            });
        let item = Item::new(label.clone()).checked(pane.state().relaxed());
        Control {
            width: button_width(&label),
            inline: div()
                .debug_selector(|| "diff-context".to_owned())
                .child(button)
                .into_any_element(),
            entries: vec![picks(item, on_pick, Command::ToggleRelaxed)],
        }
    });
    let layout = layout_control(layout_id, pane, theme, on_pick);
    let names = names_control(pane, theme, on_pick);
    [view, layout]
        .into_iter()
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
        .on_click(move |_, window, cx| {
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
            on_pick,
            Command::ItemNames,
        )],
    }
}

/// The settings used less, always in the menu.
pub(super) fn menu_entries(pane: &DiffPane, on_pick: &OnPick) -> Vec<Entry> {
    let step = |label: &'static str, command| picks(Item::new(label), on_pick, command);
    let history = (!pane.is_read_only()).then(|| {
        [
            step("Refresh", Command::Reload),
            Entry::Separator,
            step("Older turn", Command::OlderTurn),
            step("Newer turn", Command::NewerTurn),
            step("Older edit", Command::OlderEdit),
            step("Newer edit", Command::NewerEdit),
            Entry::Separator,
            picks(
                Item::new("Follow edits").checked(pane.following()),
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
            picks(threads, on_pick, Command::Threads),
            Entry::Separator,
            step("Fold all", Command::FoldAll),
            step("Expand all", Command::ExpandAll),
        ])
        .collect()
}

/// The menu button of the header named `key`, with the menu while it hangs there.
pub(super) fn more(
    this: &Shell,
    key: &str,
    entries: Vec<Entry>,
    cx: &Context<'_, Shell>,
) -> AnyElement {
    let shell = cx.weak_entity();
    let name = key.to_owned();
    let button = IconButton::new(
        "diff-more",
        Lucide::Ellipsis,
        "More diff settings",
        &this.theme,
    )
    .on_click(move |_, window, cx| {
        shell
            .update(cx, |shell, cx| click(shell, &name, &entries, window, cx))
            .unwrap_or_default();
    });
    let pressed = cx.weak_entity();
    let menu = this
        .diff_header
        .open
        .as_ref()
        .filter(|(open, _)| open == key)
        .map(|(_, menu)| menu.hanging(&this.theme));
    div()
        .debug_selector(|| "diff-more".to_owned())
        .relative()
        .flex_none()
        .flex()
        .flex_col()
        .items_end()
        .capture_any_mouse_down(move |_, _, cx| {
            let _gone = pressed.update(cx, |shell, _| {
                shell.diff_header.was_open = shell.diff_header.open.is_some();
            });
        })
        .child(button)
        .children(menu)
        .into_any_element()
}

/// A second press on the button closes the menu its first one opened.
fn click(
    this: &mut Shell,
    key: &str,
    entries: &[Entry],
    window: &mut Window,
    cx: &mut Context<'_, Shell>,
) {
    if !std::mem::take(&mut this.diff_header.was_open) {
        let menu = Dropped::open(entries, &this.theme, window, cx, |shell, cx| {
            shell.diff_header.open = None;
            cx.notify();
        });
        this.diff_header.open = Some((key.to_owned(), menu));
    }
    cx.notify();
}
