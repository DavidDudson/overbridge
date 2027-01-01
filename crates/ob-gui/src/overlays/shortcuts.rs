//! Every key the window takes, grouped by where it applies (`key_groups`).

use gpui::{
    App, ClickEvent, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce,
    ScrollHandle, Styled as _, Window, div, px, relative,
};
use ob_gui_api::control_ids::SHORTCUTS_CLOSE;
use ob_gui_api::metrics::{radius, size, space, text};
use ob_gui_api::{Theme, Token};

use crate::click_log::Press as _;
use crate::controls::paint;
use crate::fonts::Typeset as _;
use crate::key_groups::{Group, Place, groups};
use crate::overlays::key_hint::KeyHint;
use crate::overlays::surface;

type OnClose = Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

const COLUMNS: usize = 4;

/// Each group goes onto the shortest column, so the first stays at the top left.
fn columns(groups: Vec<Group>) -> [Vec<Group>; COLUMNS] {
    let mut columns: [(usize, Vec<Group>); COLUMNS] = std::array::from_fn(|_| (0, Vec::new()));
    for group in groups {
        if let Some((height, column)) = columns.iter_mut().min_by_key(|(height, _)| *height) {
            // The heading and the gap under the group take about two rows.
            *height = height.saturating_add(group.rows.len()).saturating_add(2);
            column.push(group);
        }
    }

    columns.map(|(_, column)| column)
}

fn without(groups: Vec<Group>, hidden: Option<&str>) -> Vec<Group> {
    groups
        .into_iter()
        .map(|group| Group {
            rows: group
                .rows
                .into_iter()
                .filter(|row| !(row.header && hidden == Some(row.key.as_str())))
                .collect(),
            ..group
        })
        .collect()
}

/// The config's chords follow the leading group, so they show without scrolling; its other
/// keys follow their own pane's group.
fn with_configured(mut all: Vec<Group>, configured: Vec<Group>) -> Vec<Group> {
    for extra in configured {
        let after = if extra.place == Place::Chords {
            Some(0)
        } else {
            all.iter().position(|group| group.place == extra.place)
        };
        let at = after.map_or(all.len(), |at| at.saturating_add(1).min(all.len()));
        all.insert(at, extra);
    }
    all
}

#[derive(IntoElement)]
pub(crate) struct Shortcuts {
    theme: Theme,
    here: Place,
    leader: Option<String>,
    configured: Vec<Group>,
    hidden: Option<&'static str>,
    scroll: ScrollHandle,
    on_close: Option<OnClose>,
}

impl Shortcuts {
    /// `here` leads the sheet; `leader` is the button chord, when one is set.
    pub(crate) fn new(
        theme: &Theme,
        here: Place,
        leader: Option<String>,
        scroll: &ScrollHandle,
    ) -> Self {
        Self {
            theme: theme.clone(),
            here,
            leader,
            configured: Vec::new(),
            hidden: None,
            scroll: scroll.clone(),
            on_close: None,
        }
    }

    pub(crate) fn configured(mut self, groups: Vec<Group>) -> Self {
        self.configured = groups;
        self
    }

    /// Leaves out the leader row of an action the header does not offer.
    pub(crate) const fn hiding(mut self, action: Option<&'static str>) -> Self {
        self.hidden = action;
        self
    }

    pub(crate) fn on_close(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_close = Some(Box::new(handler));
        self
    }

    /// Without the layer under it.
    pub(crate) fn card(
        theme: &Theme,
        here: Place,
        leader: Option<&str>,
        configured: Vec<Group>,
        hidden: Option<&str>,
    ) -> gpui::Div {
        let ink = |token| paint(theme, Some(token));
        let group = |group: Group| {
            div()
                .flex()
                .flex_col()
                .gap(px(f32::from(space::S4)))
                .child(
                    div()
                        .typeset(text::LABEL_STRONG)
                        .text_color(ink(Token::InkBright))
                        .child(group.title),
                )
                .children(group.rows.into_iter().map(|row| {
                    let (key, does) = (row.keys, row.does);
                    div()
                        .flex()
                        .justify_between()
                        .gap(px(f32::from(space::S8)))
                        .child(div().text_color(ink(Token::Ink)).child(does))
                        .child(KeyHint::new(&key, theme))
                }))
        };
        let shown = without(groups(here, leader), hidden);
        let columns = columns(with_configured(shown, configured)).map(|column| {
            div()
                .w(px(f32::from(size::SHEET_COLUMN)))
                .flex_none()
                .flex()
                .flex_col()
                .gap(px(f32::from(space::S16)))
                .children(column.into_iter().map(group))
        });

        surface(div(), theme, radius::POPUP)
            .flex()
            .flex_wrap()
            .items_start()
            .gap(px(f32::from(space::S24)))
            .p(px(f32::from(space::S16)))
            .typeset(text::LABEL)
            .children(columns)
    }
}

impl RenderOnce for Shortcuts {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        use gpui::StatefulInteractiveElement as _;

        let close = self.on_close;
        let layer = div()
            .id("shortcuts")
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .child(
                Self::card(
                    &self.theme,
                    self.here,
                    self.leader.as_deref(),
                    self.configured,
                    self.hidden,
                )
                .id("shortcuts-card")
                .max_w(relative(0.95))
                .max_h(relative(0.9))
                .overflow_y_scroll()
                .track_scroll(&self.scroll)
                .on_click(|_, _, cx| cx.stop_propagation()),
            );
        match close {
            Some(close) => layer.on_press(SHORTCUTS_CLOSE, close),
            None => layer,
        }
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn a_hidden_header_action_loses_its_row_alone() {
        let rows = |groups: Vec<Group>| groups.iter().map(|group| group.rows.len()).sum::<usize>();
        let all = rows(groups(Place::List, Some("space")));
        let apps = crate::pr_header::HeaderAction::Apps.id();

        let left = without(groups(Place::List, Some("space")), Some(apps));

        assert_eq!(all - rows(left), 1);
    }

    #[test]
    fn every_group_lands_in_a_column_and_the_first_leads() {
        let columns = columns(groups(Place::Diff, None));

        assert_eq!(columns.iter().map(Vec::len).sum::<usize>(), 28);
        assert_eq!(columns[0].first().map(|group| group.title), Some("Diff"));
    }

    #[test]
    fn chords_from_config_show_beside_the_leading_group() {
        let chords = crate::key_groups::configured(
            &[],
            &[],
            &[("alt-g".to_owned(), "lazy note".to_owned())],
            None,
        );

        let columns = columns(with_configured(groups(Place::Diff, None), chords));

        assert_eq!(
            columns[1].first().map(|group| group.title),
            Some("Chords · from config")
        );
    }
}
