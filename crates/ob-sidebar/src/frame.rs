//! The whole sidebar as rows (`renderSidebar`, `workspacesTitle` of `src/sidebar.ts`).

use ob_termtext::{Color, box_bottom, box_divider, box_row, box_top};

use crate::card::{CardView, entry_lines, header_at, starts_lane};
use crate::entry::{Entry, Section};
use crate::finished::{Finished, finished_rows};
use crate::footer::{Footer, footer_rows};
use crate::help::border_label;
use crate::lane::wants_you;
use crate::limits::{Hours, limit_rows};
use crate::scroll::pinned_count;
use crate::sort::SidebarSort;
use ob_state::Limits;

/// Rows above the cards of the Workspaces frame: its top border.
pub(crate) const CHROME_TOP: usize = 1;
/// Rows under them: the divider, the two limit rows and the bottom border.
pub(crate) const CHROME_BOTTOM: usize = 4;
const PINNED_TITLE: &str = "Orchestration";

/// What `render_sidebar` draws beyond the list and the current card: the viewport and the pieces set into the frame.
#[derive(Debug, Clone)]
pub struct Frame<'a> {
    /// How far the workspaces are scrolled: an index into them.
    pub offset: usize,
    pub height: usize,
    pub width: usize,
    pub limits: Option<&'a Limits>,
    /// Epoch milliseconds.
    pub now: f64,
    pub version: &'a str,
    pub footer: &'a Footer,
    pub view: &'a CardView,
    /// How the workspaces are ordered, shown in the Workspaces title.
    pub sort: Option<&'a SidebarSort>,
    /// The decorator whose groups head the frame, shown in its title.
    pub grouping: Option<&'a str>,
    /// How many workspaces the focused view hides; none when the view is not focused.
    pub hidden: Option<usize>,
    /// The open help panel's rows, which sit above the bottom border.
    pub help: &'a [String],
    pub hours: Hours<'a>,
    pub finished: &'a [Finished],
}

/// The Workspaces frame title: with how many agents want you once any do, the sort, a decorator's group view and the focused view.
#[must_use]
pub fn workspaces_title(
    list: &[Entry],
    mode: Option<&SidebarSort>,
    hidden: Option<usize>,
    grouping: Option<&str>,
) -> String {
    let wanting = list
        .iter()
        .filter(|entry| entry.section != Section::Orchestration && wants_you(entry))
        .count();
    let base = if wanting > 0 {
        format!("Workspaces · {wanting} need you")
    } else {
        "Workspaces".to_owned()
    };
    let sorted = mode.map_or_else(
        || base.clone(),
        |found| format!("{base} · {}", found.label()),
    );
    let grouped = grouping.map_or_else(
        || sorted.clone(),
        |name| format!("{sorted} · {name} groups"),
    );

    hidden.map_or_else(
        || grouped.clone(),
        |count| format!("{grouped} · focus, {count} hidden"),
    )
}

/// The rows of `list[from..to]`, each lane's header above its first card.
fn cards(
    list: &[Entry],
    range: (usize, usize),
    current: i64,
    inner: usize,
    view: &CardView,
) -> Vec<String> {
    let pinned = pinned_count(list);
    let (from, to) = range;

    list.iter()
        .enumerate()
        .skip(from)
        .take(to.saturating_sub(from))
        .flat_map(|(position, entry)| {
            let header = starts_lane(list, position).then(|| header_at(list, position, inner));
            let index = i64::try_from(position)
                .unwrap_or(0)
                .saturating_sub(i64::try_from(pinned).unwrap_or(0));
            let selected = i64::try_from(position).unwrap_or(-1) == current;

            header
                .into_iter()
                .chain(entry_lines(entry, index, selected, inner, view))
        })
        .collect()
}

/// The whole sidebar as `frame.height` rows of `frame.width` columns. A rounded frame titled "Orchestration" holds a card per orchestration tab; below it a frame titled "Workspaces" holds a card per workspace, scrolled by `offset`, then a divider, the usage limits and any footer row, with the `? keys` hint and version set into the bottom border. `current` indexes the whole list.
#[must_use]
pub fn render_sidebar(list: &[Entry], current: i64, frame: &Frame<'_>) -> Vec<String> {
    let inner = frame.width.saturating_sub(4);
    let footer = footer_rows(frame.footer, inner);
    let pinned = pinned_count(list);
    let pinned_frame: Vec<String> = if pinned > 0 {
        std::iter::once(box_top(PINNED_TITLE, frame.width))
            .chain(
                cards(list, (0, pinned), current, inner, frame.view)
                    .iter()
                    .map(|row| box_row(row)),
            )
            .chain(std::iter::once(box_bottom(frame.width, "", Color::Yellow)))
            .collect()
    } else {
        Vec::new()
    };
    let body_rows = frame
        .height
        .saturating_sub(pinned_frame.len())
        .saturating_sub(CHROME_TOP)
        .saturating_sub(CHROME_BOTTOM)
        .saturating_sub(footer.len())
        .saturating_sub(frame.help.len());
    let visible: Vec<String> = cards(
        list,
        (pinned.saturating_add(frame.offset), list.len()),
        current,
        inner,
        frame.view,
    )
    .into_iter()
    .take(body_rows)
    .collect();
    let tail = finished_rows(
        frame.finished,
        inner,
        frame.now,
        body_rows.saturating_sub(visible.len()),
    );
    let filler = body_rows
        .saturating_sub(visible.len())
        .saturating_sub(tail.len());
    let body = visible
        .into_iter()
        .chain(tail)
        .chain(std::iter::repeat_n(" ".repeat(inner), filler))
        .take(body_rows);

    pinned_frame
        .into_iter()
        .chain(std::iter::once(box_top(
            &workspaces_title(list, frame.sort, frame.hidden, frame.grouping),
            frame.width,
        )))
        .chain(body.map(|row| box_row(&row)))
        .chain(std::iter::once(box_divider(frame.width)))
        .chain(
            limit_rows(frame.limits, inner, frame.now, frame.hours)
                .iter()
                .map(|row| box_row(row)),
        )
        .chain(footer.iter().map(|row| box_row(row)))
        .chain(frame.help.iter().cloned())
        .chain(std::iter::once(box_bottom(
            frame.width,
            &border_label(frame.version),
            Color::Grey,
        )))
        .collect()
}
