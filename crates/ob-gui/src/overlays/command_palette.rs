//! The global search popover. `ob_gui_api::search` groups and ranks; this draws the rows and reports what was
//! chosen. The first result is selected, and Tab picks another of its actions.

use std::rc::Rc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AppContext as _, Context, Div, Entity, EventEmitter, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, Styled as _, WeakEntity, Window, div, px,
};
use gpui_component::command::{Command, CommandGroup, CommandItem, CommandState};
use gpui_component::input::{IndentInline, OutdentInline};
use gpui_component::{Disableable as _, IndexPath, Sizable as _, WindowExt as _};
use ob_gui_api::control_ids::{PALETTE_CHOOSE, PALETTE_SECONDARY};
use ob_gui_api::metrics::{radius, space, text};
use ob_gui_api::{Content, Hit, Query, Section, Theme, Token, sections};

use super::surface;
use crate::click_log;
use crate::controls::button::{Button, Variant};
use crate::controls::paint;
use crate::fonts::Typeset as _;
use crate::match_text::marked;

const WIDTH: f32 = 560.0;
const QUERY_ROW: f32 = 44.0;
/// A 32px row less the library's padding.
const ROW_CONTENT: f32 = 20.0;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Chosen {
    /// The result's.
    pub(crate) id: SharedString,
    /// The secondary action's, when that was chosen over the primary one.
    pub(crate) action: Option<SharedString>,
}

fn results(shown: &[Section]) -> usize {
    shown.iter().map(|section| section.rows.len()).sum()
}

/// One arm for each shape of row: all a new kind of result adds here.
fn body(content: &Content, query: &Query, theme: &Theme) -> Div {
    let line = div().flex().items_center().gap(px(f32::from(space::S8)));
    match content {
        Content::Line { lead, label } => line
            .children(lead.clone().map(|lead| {
                div()
                    .typeset(text::READOUT)
                    .text_color(paint(theme, Some(Token::InkMuted)))
                    .child(marked(lead, query))
            }))
            .child(marked(label.clone(), query)),
    }
}

/// What every row of one redraw is drawn with.
#[derive(Clone)]
struct Drawing {
    query: Query,
    theme: Theme,
    palette: WeakEntity<CommandPalette>,
}

/// `picked` is the action Enter would run, on the selected row only.
fn row(at: usize, hit: &Hit, picked: Option<usize>, drawing: &Drawing) -> Div {
    let Drawing {
        query,
        theme,
        palette: this,
    } = drawing;
    let muted = paint(theme, Some(Token::InkMuted));
    let buttons = hit
        .secondary
        .iter()
        .zip(1_usize..)
        .map(|(secondary, action)| {
            let this = this.clone();
            let variant = if picked == Some(action) {
                Variant::Primary
            } else {
                Variant::Ghost
            };
            let id = SharedString::from(secondary.id.clone());

            let button = Button::new(id, secondary.label.clone(), theme)
                .variant(variant)
                .disabled(hit.reason.is_some())
                .on_press(PALETTE_SECONDARY, move |_, window, cx| {
                    // The row underneath would run the primary action.
                    cx.stop_propagation();
                    this.update(cx, |palette, cx| palette.confirm(at, action, window, cx))
                        .unwrap_or_default();
                });

            div()
                .debug_selector(|| format!("palette-action-{action}"))
                .child(button)
        });

    div()
        .flex()
        .w_full()
        .items_center()
        .gap(px(f32::from(space::S8)))
        .h(px(ROW_CONTENT))
        .typeset(text::LABEL)
        .child(body(&hit.content, query, theme))
        .child(
            div()
                .ml_auto()
                .flex()
                .items_center()
                .gap(px(f32::from(space::S8)))
                .children(
                    hit.reason
                        .clone()
                        .map(|reason| div().typeset(text::CAPTION).text_color(muted).child(reason)),
                )
                .children(buttons),
        )
}

/// The row's accessible name. It ends in the picked action, which only a button's colour shows.
fn spoken(hit: &Hit, picked: Option<usize>) -> String {
    let action = picked
        .and_then(|picked| picked.checked_sub(1))
        .and_then(|at| hit.secondary.get(at));
    let label = hit.content.label();

    action.map_or_else(
        || label.to_owned(),
        |action| format!("{label}, {}", action.label),
    )
}

fn item(at: usize, hit: Rc<Hit>, picked: Option<usize>, drawing: Drawing) -> CommandItem {
    let disabled = hit.reason.is_some();

    CommandItem::new()
        .label(spoken(&hit, picked))
        .disabled(disabled)
        .child(move |_, _| {
            row(at, &hit, picked, &drawing).when(!disabled, gpui::Styled::cursor_pointer)
        })
}

pub(crate) struct CommandPalette {
    state: Entity<CommandState>,
    hits: Vec<Rc<Hit>>,
    recents: Vec<SharedString>,
    shown: Vec<Section>,
    /// What `shown` answers, so a redraw does not rank again.
    ranked: Option<SharedString>,
    /// The result an action other than the primary is picked on, and which.
    picked: Option<(usize, usize)>,
    theme: Theme,
    in_dialog: bool,
}

impl EventEmitter<Chosen> for CommandPalette {}

impl CommandPalette {
    pub(crate) fn new(
        hits: Vec<Hit>,
        recents: Vec<SharedString>,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Self {
        Self {
            state: cx.new(|cx| CommandState::new(window, cx)),
            hits: hits.into_iter().map(Rc::new).collect(),
            recents,
            shown: Vec::new(),
            ranked: None,
            picked: None,
            theme: theme.clone(),
            in_dialog: false,
        }
    }

    pub(crate) fn set_theme(&mut self, theme: Theme) {
        self.theme = theme;
    }

    pub(crate) fn set_query(&self, query: &str, window: &mut Window, cx: &mut Context<'_, Self>) {
        let query = SharedString::from(query.to_owned());
        self.state
            .update(cx, |state, cx| state.set_query(query, window, cx));
    }

    /// Escape closes it.
    pub(crate) fn open(palette: &Entity<Self>, window: &mut Window, cx: &mut gpui::App) {
        let state = palette.update(cx, |palette, _| {
            palette.in_dialog = true;
            palette.state.clone()
        });
        let top = px(f32::from(window.viewport_size().height) / 6.0);
        // The last search is not part of the next one.
        state.update(cx, |state, cx| state.set_query("", window, cx));
        let palette = palette.clone();
        window.open_dialog(cx, move |dialog, _, _| {
            // Escape and a click outside end it too: a later choice must not close someone else's dialog.
            let closed = palette.clone();
            dialog
                .on_close(move |_, _, cx| closed.update(cx, |palette, _| palette.in_dialog = false))
                .width(px(WIDTH))
                .margin_top(top)
                .overlay(false)
                .close_button(false)
                .border_0()
                .p_0()
                .child(palette.clone())
        });
        window.defer(cx, move |window, cx| {
            state.update(cx, |state, cx| state.focus(window, cx));
        });
    }

    fn hit_at(&self, at: IndexPath) -> Option<usize> {
        self.shown
            .get(at.section)
            .and_then(|section| section.rows.get(at.row))
            .copied()
    }

    fn selected(&self, cx: &Context<'_, Self>) -> Option<usize> {
        self.state
            .read(cx)
            .selected_index()
            .and_then(|at| self.hit_at(at))
    }

    /// The action picked on result `at`.
    fn action_on(&self, at: usize) -> usize {
        self.picked
            .filter(|(on, _)| *on == at)
            .map_or(0, |(_, action)| action)
    }

    /// Whether the selected result had another action to move to.
    fn cycle(&mut self, back: bool, cx: &mut Context<'_, Self>) -> bool {
        let Some(at) = self.selected(cx) else {
            return false;
        };
        let Some(hit) = self.hits.get(at).filter(|hit| !hit.secondary.is_empty()) else {
            return false;
        };
        self.picked = Some((at, hit.next_action(self.action_on(at), back)));
        cx.notify();
        true
    }

    fn choose(&mut self, row: IndexPath, window: &mut Window, cx: &mut Context<'_, Self>) {
        let Some(at) = self.hit_at(row) else {
            return;
        };
        click_log::record(PALETTE_CHOOSE, window, cx);
        self.confirm(at, self.action_on(at), window, cx);
    }

    fn confirm(
        &mut self,
        at: usize,
        action: usize,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(hit) = self.hits.get(at) else {
            return;
        };
        let chosen = Chosen {
            id: hit.id.clone().into(),
            action: hit.secondary_id(action).map(|id| id.to_owned().into()),
        };
        if std::mem::take(&mut self.in_dialog) {
            window.close_dialog(cx);
        }
        cx.emit(chosen);
    }

    fn command(&self, query: &str, selected: Option<usize>, this: WeakEntity<Self>) -> Command {
        let drawing = Drawing {
            query: Query::new(query),
            theme: self.theme.clone(),
            palette: this.clone(),
        };
        let confirmed = this;
        let command = Command::new(&self.state)
            .filterable(false)
            .bordered(false)
            .large()
            .placeholder("Search or run")
            .on_confirm(move |at, window, cx| {
                confirmed
                    .update(cx, |palette, cx| palette.choose(at, window, cx))
                    .unwrap_or_default();
            });
        self.shown.iter().fold(command, |command, section| {
            let items = section.rows.iter().filter_map(|&at| {
                let hit = Rc::clone(self.hits.get(at)?);
                let picked = (selected == Some(at)).then(|| self.action_on(at));

                Some(item(at, hit, picked, drawing.clone()))
            });

            command.group(CommandGroup::new().label(section.title).items(items))
        })
    }
}

impl Render for CommandPalette {
    fn render(&mut self, _: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let query = self.state.read(cx).query(cx);
        if self.ranked.as_ref() != Some(&query) {
            self.shown = sections(&self.hits, &self.recents, &query);
            self.ranked = Some(query.clone());
            self.picked = None;
        }
        let selected = self.selected(cx);
        // A picked action shows on the selected row only, so it ends when the selection leaves.
        self.picked = self.picked.filter(|(on, _)| Some(*on) == selected);
        let count = (!query.trim().is_empty()).then(|| {
            div()
                .absolute()
                .top_0()
                .right(px(14.0))
                .h(px(QUERY_ROW))
                .flex()
                .items_center()
                .typeset(text::CAPTION)
                .text_color(paint(&self.theme, Some(Token::InkMuted)))
                .child(SharedString::from(match results(&self.shown) {
                    1 => "1 result".to_owned(),
                    count => format!("{count} results"),
                }))
        });
        surface(div(), &self.theme, radius::POPUP)
            .relative()
            .flex_none()
            .w(px(WIDTH))
            .pb(px(f32::from(space::S4)))
            // Tab reaches the field first, so it is taken from the field, and left to it with nothing to pick.
            .capture_action(cx.listener(|palette, _: &IndentInline, _, cx| {
                if palette.cycle(false, cx) {
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|palette, _: &OutdentInline, _, cx| {
                if palette.cycle(true, cx) {
                    cx.stop_propagation();
                }
            }))
            .child(self.command(&query, selected, cx.weak_entity()))
            .children(count)
    }
}

#[cfg(test)]
mod tests {
    use gpui::TestAppContext;
    use ob_gui_api::{Kind, Secondary};
    use pretty_assertions::assert_eq;

    use super::*;

    #[gpui::test]
    fn a_rows_accessible_name_says_which_other_action_enter_will_run(_cx: &mut TestAppContext) {
        let hit = Hit {
            secondary: vec![Secondary {
                id: "ws:a/web".to_owned(),
                label: "Open in browser".to_owned(),
            }],
            ..Hit::new("ws:a", Kind::Action, "a")
        };

        let names = [None, Some(0), Some(1)].map(|picked| spoken(&hit, picked));

        assert_eq!(names, ["a", "a", "a, Open in browser"]);
    }

    #[gpui::test]
    fn a_picked_action_is_dropped_when_the_selection_leaves_its_row(cx: &mut TestAppContext) {
        let theme = Theme::darcula();
        cx.update(|cx| crate::kit::init(&theme, cx));
        let first = Hit {
            secondary: vec![Secondary {
                id: "ws:a/web".to_owned(),
                label: "Open in browser".to_owned(),
            }],
            ..Hit::new("ws:a", Kind::Action, "a")
        };
        let hits = vec![first, Hit::new("ws:b", Kind::Action, "b")];
        let mut made = None;
        let (_, cx) = cx.add_window_view(|window, cx| {
            let palette = cx.new(|cx| CommandPalette::new(hits, Vec::new(), &theme, window, cx));
            made = Some(palette.clone());
            gpui_component::Root::new(palette, window, cx)
        });
        let palette = made.expect("a palette");
        let chosen = Rc::new(std::cell::RefCell::new(Vec::new()));
        let seen = Rc::clone(&chosen);
        cx.update(|window, cx| {
            cx.subscribe(&palette, move |_, choice: &Chosen, _| {
                seen.borrow_mut().push(choice.action.clone());
            })
            .detach();
            CommandPalette::open(&palette, window, cx);
        });
        cx.run_until_parked();

        cx.simulate_keystrokes("tab down up enter");

        assert_eq!(*chosen.borrow(), [None]);
    }

    #[gpui::test]
    fn enter_runs_the_primary_action_and_tab_or_the_pointer_picks_another(cx: &mut TestAppContext) {
        let theme = Theme::darcula();
        cx.update(|cx| crate::kit::init(&theme, cx));
        let hit = Hit {
            secondary: vec![Secondary {
                id: "ws:a/web".to_owned(),
                label: "Open in browser".to_owned(),
            }],
            ..Hit::new("ws:a", Kind::Action, "a")
        };
        let mut made = None;
        let (_, cx) = cx.add_window_view(|window, cx| {
            let palette =
                cx.new(|cx| CommandPalette::new(vec![hit], Vec::new(), &theme, window, cx));
            made = Some(palette.clone());
            gpui_component::Root::new(palette, window, cx)
        });
        let palette = made.expect("a palette");
        let chosen = Rc::new(std::cell::RefCell::new(Vec::new()));
        let seen = Rc::clone(&chosen);
        cx.update(|window, cx| {
            cx.subscribe(&palette, move |_, choice: &Chosen, _| {
                seen.borrow_mut().push(choice.action.clone());
            })
            .detach();
            CommandPalette::open(&palette, window, cx);
        });
        cx.run_until_parked();

        cx.simulate_keystrokes("enter");
        cx.update(|window, cx| CommandPalette::open(&palette, window, cx));
        cx.run_until_parked();
        cx.simulate_keystrokes("tab enter");
        cx.update(|window, cx| CommandPalette::open(&palette, window, cx));
        cx.run_until_parked();
        let button = cx.debug_bounds("palette-action-1").expect("the button");
        cx.simulate_click(button.center(), gpui::Modifiers::none());

        let web = Some(SharedString::from("ws:a/web"));
        assert_eq!(*chosen.borrow(), [None, web.clone(), web]);
    }
}
