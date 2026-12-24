//! `CommandPalette`: goes to or runs anything by typing part of its name. Recents show before typing, the first result is
//! selected, and a query nothing matches offers to start a thread with it.

use std::ops::Range;

use gpui::{
    AppContext as _, Context, Div, Entity, EventEmitter, FontWeight, HighlightStyle, IntoElement,
    ParentElement as _, Render, SharedString, Styled as _, StyledText, UnderlineStyle, WeakEntity,
    Window, div, px,
};
use gpui_component::command::{Command, CommandGroup, CommandItem, CommandState};
use gpui_component::{Disableable as _, IndexPath, Sizable as _, WindowExt as _};
use ob_gui_api::metrics::{radius, space, text};
use ob_gui_api::{Theme, Token};

use super::key_hint::KeyHint;
use super::surface;
use crate::controls::paint;
use crate::fonts::Typeset as _;

const WIDTH: f32 = 560.0;
const QUERY_ROW: f32 = 44.0;
/// The content of a 32px row, inside the padding the library gives it.
const ROW_CONTENT: f32 = 20.0;
const RECENT: &str = "Recent";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Entry {
    pub(crate) id: SharedString,
    pub(crate) label: SharedString,
    /// Drawn before the label, such as a pull request number.
    pub(crate) lead: Option<SharedString>,
    pub(crate) key: Option<SharedString>,
    /// Why it cannot run now. It still shows.
    pub(crate) reason: Option<SharedString>,
}

impl Entry {
    pub(crate) fn new(id: impl Into<SharedString>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            lead: None,
            key: None,
            reason: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Group {
    pub(crate) title: SharedString,
    pub(crate) entries: Vec<Entry>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Row {
    Entry(Entry),
    NewThread(SharedString),
}

/// What was picked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Chosen {
    Entry(SharedString),
    NewThread(SharedString),
}

/// Where `query` first occurs in `label`, ignoring case, as bytes of `label`.
fn matched(label: &str, query: &str) -> Option<Range<usize>> {
    let wanted: Vec<char> = query.chars().flat_map(char::to_lowercase).collect();
    if wanted.is_empty() {
        return None;
    }
    // Each lowercase character with the bytes of the one it came from.
    let lowered: Vec<(Range<usize>, char)> = label
        .char_indices()
        .flat_map(|(at, next)| {
            let span = at..at.saturating_add(next.len_utf8());
            next.to_lowercase().map(move |lower| (span.clone(), lower))
        })
        .collect();
    lowered.windows(wanted.len()).find_map(|window| {
        let same = window.iter().map(|(_, lower)| lower).eq(&wanted);
        let (first, last) = (window.first()?, window.last()?);
        same.then_some(first.0.start..last.0.end)
    })
}

fn section(title: &str, entries: Vec<Entry>) -> Option<(SharedString, Vec<Row>)> {
    let rows: Vec<Row> = entries.into_iter().map(Row::Entry).collect();
    (!rows.is_empty()).then(|| (SharedString::from(title.to_owned()), rows))
}

/// The titled rows to show. `recents` are ids, newest first.
fn sections(
    groups: &[Group],
    recents: &[SharedString],
    query: &str,
) -> Vec<(SharedString, Vec<Row>)> {
    let query = query.trim();
    if query.is_empty() {
        let all = || groups.iter().flat_map(|group| &group.entries);
        let recent = recents
            .iter()
            .filter_map(|id| all().find(|entry| entry.id == *id).cloned())
            .collect();
        let rest = groups.iter().filter_map(|group| {
            let entries = group.entries.iter();
            let entries = entries.filter(|entry| !recents.contains(&entry.id));
            section(&group.title, entries.cloned().collect())
        });
        return section(RECENT, recent).into_iter().chain(rest).collect();
    }
    let found: Vec<_> = groups
        .iter()
        .filter_map(|group| {
            let hit = |entry: &&Entry| {
                matched(&entry.label, query).is_some()
                    || entry
                        .lead
                        .as_ref()
                        .is_some_and(|lead| matched(lead, query).is_some())
            };
            section(
                &group.title,
                group.entries.iter().filter(hit).cloned().collect(),
            )
        })
        .collect();
    if found.is_empty() {
        let thread = Row::NewThread(SharedString::from(query.to_owned()));
        return vec![(SharedString::default(), vec![thread])];
    }
    found
}

fn results(shown: &[(SharedString, Vec<Row>)]) -> usize {
    shown
        .iter()
        .flat_map(|(_, rows)| rows)
        .filter(|row| matches!(row, Row::Entry(_)))
        .count()
}

/// A label with what was typed in bold and underlined.
fn marked(label: SharedString, query: &str) -> StyledText {
    let style = HighlightStyle {
        font_weight: Some(FontWeight::BOLD),
        underline: Some(UnderlineStyle {
            thickness: px(1.0),
            ..UnderlineStyle::default()
        }),
        ..HighlightStyle::default()
    };
    let hits = matched(&label, query).map(|hit| (hit, style));
    StyledText::new(label).with_highlights(hits)
}

fn content(row: &Row, query: &str, theme: &Theme) -> Div {
    let muted = paint(theme, Some(Token::InkMuted));
    let line = div()
        .flex()
        .w_full()
        .items_center()
        .gap(px(f32::from(space::S8)))
        .h(px(ROW_CONTENT))
        .typeset(text::LABEL);
    match row {
        Row::NewThread(query) => {
            line.child(SharedString::from(format!("Start a new thread: {query}")))
        }
        Row::Entry(entry) => line
            .children(entry.lead.clone().map(|lead| {
                div()
                    .typeset(text::READOUT)
                    .text_color(muted)
                    .child(marked(lead, query))
            }))
            .child(marked(entry.label.clone(), query))
            .children(entry.reason.clone().map(|reason| {
                div()
                    .ml_auto()
                    .typeset(text::CAPTION)
                    .text_color(muted)
                    .child(reason)
            }))
            .children(entry.key.as_ref().map(|key| {
                let hint = div().child(KeyHint::new(key, theme));
                if entry.reason.is_none() {
                    hint.ml_auto()
                } else {
                    hint
                }
            })),
    }
}

fn item(row: &Row, query: &str, theme: &Theme) -> CommandItem {
    let (label, disabled) = match row {
        Row::Entry(entry) => (entry.label.clone(), entry.reason.is_some()),
        Row::NewThread(query) => (query.clone(), false),
    };
    let (row, query, theme) = (row.clone(), query.to_owned(), theme.clone());
    CommandItem::new()
        .label(label)
        .disabled(disabled)
        .child(move |_, _| content(&row, &query, &theme))
}

pub(crate) struct CommandPalette {
    state: Entity<CommandState>,
    groups: Vec<Group>,
    recents: Vec<SharedString>,
    shown: Vec<(SharedString, Vec<Row>)>,
    theme: Theme,
    in_dialog: bool,
    offers_thread: bool,
}

impl EventEmitter<Chosen> for CommandPalette {}

impl CommandPalette {
    pub(crate) fn new(
        groups: Vec<Group>,
        recents: Vec<SharedString>,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Self {
        Self {
            state: cx.new(|cx| CommandState::new(window, cx)),
            groups,
            recents,
            shown: Vec::new(),
            theme: theme.clone(),
            in_dialog: false,
            offers_thread: true,
        }
    }

    /// A query nothing matches shows no rows, for a caller with no thread to start.
    pub(crate) const fn without_new_thread(mut self) -> Self {
        self.offers_thread = false;
        self
    }

    pub(crate) fn set_theme(&mut self, theme: Theme) {
        self.theme = theme;
    }

    pub(crate) fn set_query(&self, query: &str, window: &mut Window, cx: &mut Context<'_, Self>) {
        let query = SharedString::from(query.to_owned());
        self.state
            .update(cx, |state, cx| state.set_query(query, window, cx));
    }

    /// Opens it a sixth of the window down, with the keyboard in its field. Escape closes it.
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

    fn choose(&mut self, at: IndexPath, window: &mut Window, cx: &mut Context<'_, Self>) {
        let row = self
            .shown
            .get(at.section)
            .and_then(|(_, rows)| rows.get(at.row));
        let chosen = match row {
            Some(Row::Entry(entry)) => Chosen::Entry(entry.id.clone()),
            Some(Row::NewThread(query)) => Chosen::NewThread(query.clone()),
            None => return,
        };
        if std::mem::take(&mut self.in_dialog) {
            window.close_dialog(cx);
        }
        cx.emit(chosen);
    }

    fn command(&self, query: &str, this: WeakEntity<Self>) -> Command {
        let command = Command::new(&self.state)
            .filterable(false)
            .bordered(false)
            .large()
            .placeholder("Go to or run")
            .on_confirm(move |at, window, cx| {
                this.update(cx, |palette, cx| palette.choose(at, window, cx))
                    .unwrap_or_default();
            });
        self.shown.iter().fold(command, |command, (title, rows)| {
            let group =
                CommandGroup::new().items(rows.iter().map(|row| item(row, query, &self.theme)));
            command.group(if title.is_empty() {
                group
            } else {
                group.label(title.clone())
            })
        })
    }
}

impl Render for CommandPalette {
    fn render(&mut self, _: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let query = self.state.read(cx).query(cx);
        self.shown = sections(&self.groups, &self.recents, &query);
        if !self.offers_thread {
            self.shown
                .retain(|(_, rows)| !matches!(rows.as_slice(), [Row::NewThread(_)]));
        }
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
                .child(SharedString::from(format!(
                    "{} results",
                    results(&self.shown)
                )))
        });
        surface(div(), &self.theme, radius::POPUP)
            .relative()
            .flex_none()
            .w(px(WIDTH))
            .pb(px(f32::from(space::S4)))
            .child(self.command(&query, cx.weak_entity()))
            .children(count)
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    fn groups() -> Vec<Group> {
        let group = |title: &str, entries: Vec<Entry>| Group {
            title: title.to_owned().into(),
            entries,
        };
        let mut upgrade = Entry::new("go-4087", "Upgrade tokio");
        upgrade.lead = Some("#4087".into());
        vec![
            group(
                "Actions",
                vec![Entry::new("merge", "Merge it"), Entry::new("thaw", "Thaw")],
            ),
            group("Go to", vec![upgrade]),
        ]
    }

    /// Each section's title and the ids of its rows.
    fn shown(recents: &[&str], query: &str) -> Vec<(String, Vec<String>)> {
        let recents: Vec<SharedString> = recents.iter().map(|id| (*id).to_owned().into()).collect();
        sections(&groups(), &recents, query)
            .into_iter()
            .map(|(title, rows)| {
                let ids = rows.into_iter().map(|row| match row {
                    Row::Entry(entry) => entry.id.to_string(),
                    Row::NewThread(query) => format!("new:{query}"),
                });
                (title.to_string(), ids.collect())
            })
            .collect()
    }

    type Expected = &'static [(&'static str, &'static [&'static str])];

    #[test]
    fn recents_lead_before_typing_and_a_query_filters_or_offers_a_thread() {
        let cases: [(&[&str], &str, Expected); 5] = [
            (
                &[],
                "",
                &[("Actions", &["merge", "thaw"]), ("Go to", &["go-4087"])],
            ),
            (
                &["go-4087", "gone", "thaw"],
                " ",
                &[("Recent", &["go-4087", "thaw"]), ("Actions", &["merge"])],
            ),
            (&["thaw"], "MER", &[("Actions", &["merge"])]),
            (&[], "4087", &[("Go to", &["go-4087"])]),
            (&[], "fix login", &[("", &["new:fix login"])]),
        ];

        for (recents, query, expected) in cases {
            let expected: Vec<(String, Vec<String>)> = expected
                .iter()
                .map(|(title, ids)| {
                    (
                        (*title).to_owned(),
                        ids.iter().map(|id| (*id).to_owned()).collect(),
                    )
                })
                .collect();
            assert_eq!(shown(recents, query), expected, "{query:?}");
        }
    }

    #[test]
    fn the_match_is_marked_on_character_boundaries() {
        assert_eq!(matched("Résumé Merge", "MER"), Some(9..12));
        assert_eq!(matched("Résumé", "ésu"), Some(1..5));
        assert_eq!(matched("Merge", "x"), None);
        assert_eq!(matched("Merge", ""), None);
    }
}
