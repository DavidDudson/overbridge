//! One draw of the pane (`paintFrame` of `src/sidebar.ts`): the footer to show, the help panel's rows, the scroll that keeps the
//! current card in view and the rows of the whole frame.

use crate::card::{CardView, entry_heights};
use crate::entry::{Entry, Section};
use crate::finished::Finished;
use crate::footer::{Footer, footer_rows};
use crate::frame::{Frame, render_sidebar};
use crate::help::{HelpGroup, help_lines, panel_rows, render_help};
use crate::input::ListLayout;
use crate::limits::Hours;
use crate::pane::Pane;
use crate::scroll::{body_rows_for, clamp_scroll, pinned_count, pinned_rows_for, scroll_for};
use crate::sort::SidebarSort;
use ob_state::Limits;

/// The faults a draw may show in an idle footer, first one wins.
#[derive(Debug, Clone, Copy, Default)]
pub struct Faults<'a> {
    /// What the last key press threw.
    pub input: Option<&'a str>,
    /// This poll's: the gather, a bad layout setting, a decorator, an error hint.
    pub poll: Option<&'a str>,
}

/// What one draw reads besides the pane's own state.
#[derive(Debug, Clone)]
pub struct Paint<'a> {
    pub list: &'a [Entry],
    pub own: &'a str,
    pub height: usize,
    pub width: usize,
    /// Epoch milliseconds.
    pub now_ms: f64,
    pub limits: Option<&'a Limits>,
    pub hours: Hours<'a>,
    pub finished: &'a [Finished],
    pub version: &'a str,
    pub view: &'a CardView,
    pub sort: Option<&'a SidebarSort>,
    pub grouping: Option<&'a str>,
    pub hidden: Option<usize>,
    pub faults: Faults<'a>,
    /// The help panel's groups; read only while the panel is open.
    pub help: &'a [HelpGroup],
}

/// The user's prompt or message first, else the last key press's fault, else this poll's, else the selected orchestration card's own
/// fault (its row shows only a short form), else none.
#[must_use]
pub fn footer_to_draw(footer: &Footer, faults: Faults<'_>, selected: Option<&str>) -> Footer {
    let fault = faults.input.or(faults.poll).or(selected);

    match (footer, fault) {
        (Footer::Idle, Some(message)) => Footer::Error {
            message: message.to_owned(),
        },
        _ => footer.clone(),
    }
}

/// How far the workspaces are scrolled, kept between draws.
#[derive(Debug, Clone, Default)]
pub struct Screen {
    offset: usize,
    heights: Vec<usize>,
    rows: usize,
    pinned: usize,
}

impl Screen {
    /// The list as the last draw laid it out, which the next input is read against.
    #[must_use]
    pub fn layout(&self) -> ListLayout<'_> {
        ListLayout {
            offset: self.offset,
            heights: &self.heights,
            rows: self.rows,
            pinned: self.pinned,
        }
    }

    /// The rows of the whole frame, `paint.height` of them. Records the help panel's extent on `pane`.
    pub fn paint(&mut self, pane: &mut Pane, paint: &Paint<'_>) -> Vec<String> {
        let inner = paint.width.saturating_sub(4);
        let current = paint
            .list
            .iter()
            .position(|entry| entry.tab == paint.own)
            .unwrap_or(0);
        let heights = entry_heights(paint.list, paint.width, paint.view);
        let pinned = pinned_count(paint.list);
        let selected = paint
            .list
            .get(current)
            .filter(|entry| entry.section == Section::Orchestration)
            .and_then(|entry| entry.fault.as_deref());
        let drawn = footer_to_draw(pane.footer(), paint.faults, selected);
        let footer_count = footer_rows(&drawn, inner).len();
        let text = if pane.help().0 {
            help_lines(paint.help, inner)
        } else {
            Vec::new()
        };
        let help_count = panel_rows(pane.help().0, paint.height, text.len());

        pane.set_help_extent(text.len(), help_count);

        let rows = body_rows_for(
            paint.height,
            pinned_rows_for(&heights, pinned),
            footer_count,
            help_count,
        );
        let scrolled = if current >= pinned {
            scroll_for(
                current.saturating_sub(pinned),
                self.offset,
                heights.get(pinned..).unwrap_or_default(),
                rows,
            )
        } else {
            self.offset
        };

        self.offset = clamp_scroll(scrolled, heights.get(pinned..).unwrap_or_default(), rows);
        self.rows = rows;
        self.pinned = pinned;
        self.heights = heights;

        let help = render_help(&text, pane.help().1, help_count, paint.width);

        render_sidebar(
            paint.list,
            i64::try_from(current).unwrap_or(0),
            &Frame {
                offset: self.offset,
                height: paint.height,
                width: paint.width,
                limits: paint.limits,
                now: paint.now_ms,
                version: paint.version,
                footer: &drawn,
                view: paint.view,
                sort: paint.sort,
                grouping: paint.grouping,
                hidden: paint.hidden,
                help: &help,
                hours: paint.hours,
                finished: paint.finished,
            },
        )
    }
}
