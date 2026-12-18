//! The tab layout's widths and heights as a pure plan (`src/pane-widths.ts`).
//!
//! The sidebar holds
//! `SIDEBAR_PERCENT` of the window and the rest is split evenly between the agent pane and the diff pane beside it.

/// The sidebar's share of the window, in percent.
pub const SIDEBAR_PERCENT: i64 = 25;

/// Rows the top panel starts with, and its floor.
pub const TOP_ROWS: i64 = 3;

/// The most rows the turns panel takes.
pub const TURNS_MAX_ROWS: i64 = 12;

/// Rows the agent pane keeps at least, whatever the panels above it ask for.
const CLAUDE_MIN_ROWS: i64 = 8;

/// One pane as the multiplexer reports it, with the width of the window it sits in.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PaneBox {
    pub id: String,
    pub window: String,
    pub window_width: i64,
    pub title: String,
    pub left: i64,
    pub width: i64,
    pub active: Option<bool>,
    pub window_height: Option<i64>,
    pub height: Option<i64>,
    /// The rows the pane asked for (`@rows`).
    pub want_rows: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResizeStep {
    Width { id: String, width: i64 },
    Height { id: String, height: i64 },
}

/// True when the window the session shows is not yet as wide as the client, so its size is still settling.
#[must_use]
pub fn active_is_stale(panes: &[PaneBox], client_width: i64) -> bool {
    panes
        .iter()
        .any(|pane| pane.active == Some(true) && pane.window_width != client_width)
}

/// The sidebar's columns in a window `window_width` wide.
#[must_use]
pub const fn sidebar_width(window_width: i64) -> i64 {
    window_width.saturating_mul(SIDEBAR_PERCENT) / 100
}

fn is_kind(pane: &PaneBox, kind: &str) -> bool {
    pane.title.ends_with(&format!(" · {kind}"))
}

fn clamp(num: i64, lo: i64, hi: i64) -> i64 {
    lo.max(hi.min(num))
}

/// Panes grouped by window, in the order the windows first appear.
fn by_window(panes: &[PaneBox]) -> Vec<Vec<&PaneBox>> {
    let mut groups: Vec<(&str, Vec<&PaneBox>)> = Vec::new();

    for pane in panes {
        match groups.iter_mut().find(|(window, _)| *window == pane.window) {
            Some((_, group)) => group.push(pane),
            None => groups.push((&pane.window, vec![pane])),
        }
    }

    groups.into_iter().map(|(_, group)| group).collect()
}

/// The resizes that fix each window's widths, sidebar first.
///
/// A window with no sidebar is left alone; with
/// `client_width`, a window of any other width is left alone too (it has not been sized to the client yet).
#[must_use]
pub fn plan(panes: &[PaneBox], client_width: Option<i64>) -> Vec<ResizeStep> {
    let mut steps = Vec::new();

    for group in by_window(panes) {
        let Some(sidebar) = group
            .iter()
            .find(|pane| pane.title == "sidebar" && pane.left == 0)
        else {
            continue;
        };
        let total = sidebar.window_width;

        if client_width.is_some_and(|client| client != total) {
            continue;
        }

        let side = sidebar_width(total);
        let sidebar_moves = sidebar.width != side;

        if sidebar_moves {
            steps.push(ResizeStep::Width {
                id: sidebar.id.clone(),
                width: side,
            });
        }

        let claude = group.iter().find(|pane| is_kind(pane, "claude"));
        let diff = group.iter().find(|pane| is_kind(pane, "diff"));
        let (Some(claude), Some(diff)) = (claude, diff) else {
            continue;
        };

        if diff.left <= claude.left {
            continue;
        }

        // a border cell sits after the sidebar and another between the agent and the diff; the agent takes the smaller half
        let content = total.saturating_sub(side).saturating_sub(2);
        let want = content / 2;

        if want < 1 {
            continue;
        }

        if sidebar_moves || claude.width != want || diff.width != content.saturating_sub(want) {
            steps.push(ResizeStep::Width {
                id: claude.id.clone(),
                width: want,
            });
        }
    }

    steps
}

/// The resizes that give the top and turns panels the rows they asked for, top first. The agent pane takes the rest.
#[must_use]
pub fn plan_heights(panes: &[PaneBox], client_width: Option<i64>) -> Vec<ResizeStep> {
    let mut steps = Vec::new();

    for group in by_window(panes) {
        let sidebar = group
            .iter()
            .find(|pane| pane.title == "sidebar" && pane.left == 0);
        let top = group
            .iter()
            .find(|pane| pane.title == "top" && pane.left > 0);
        let turns = group.iter().find(|pane| pane.title.ends_with(" · turns"));
        let claude = group.iter().find(|pane| is_kind(pane, "claude"));

        let (Some(sidebar), Some(top), Some(_)) = (sidebar, top, claude) else {
            continue;
        };
        let rows = match top.window_height {
            Some(rows) if rows > 0 => rows,
            _ => continue,
        };

        if client_width.is_some_and(|client| client != sidebar.window_width) {
            continue;
        }

        let top_want = clamp(
            top.want_rows.or(top.height).unwrap_or(TOP_ROWS),
            1,
            1.max(rows / 3),
        );

        if top.want_rows.is_some() && top.height != Some(top_want) {
            steps.push(ResizeStep::Height {
                id: top.id.clone(),
                height: top_want,
            });
        }

        let Some((turns, want)) = turns.and_then(|turns| turns.want_rows.map(|want| (turns, want)))
        else {
            continue;
        };
        let room = rows
            .saturating_sub(top_want)
            .saturating_sub(CLAUDE_MIN_ROWS)
            .saturating_sub(2);
        let turns_want = clamp(want, 1, 1.max(TURNS_MAX_ROWS.min(room)));

        if turns.height != Some(turns_want) {
            steps.push(ResizeStep::Height {
                id: turns.id.clone(),
                height: turns_want,
            });
        }
    }

    steps
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    fn pane(id: &str, title: &str, left: i64, width: i64) -> PaneBox {
        PaneBox {
            id: id.to_owned(),
            window: "@1".to_owned(),
            window_width: 100,
            title: title.to_owned(),
            left,
            width,
            ..PaneBox::default()
        }
    }

    fn wide(id: &str, width: i64) -> ResizeStep {
        ResizeStep::Width {
            id: id.to_owned(),
            width,
        }
    }

    fn tall(id: &str, height: i64) -> ResizeStep {
        ResizeStep::Height {
            id: id.to_owned(),
            height,
        }
    }

    fn row(sidebar: i64, claude: i64, diff: i64) -> Vec<PaneBox> {
        vec![
            pane("%1", "sidebar", 0, sidebar),
            pane("%2", "x · claude", 26, claude),
            pane("%3", "x · diff", 63, diff),
        ]
    }

    #[test]
    fn a_drifted_row_sets_the_sidebar_then_the_agent() {
        assert_eq!(
            plan(&row(20, 39, 36), Some(100)),
            vec![wide("%1", 25), wide("%2", 36)]
        );
    }

    #[test]
    fn a_fitted_row_needs_nothing() {
        assert_eq!(plan(&row(25, 36, 37), Some(100)), Vec::new());
    }

    #[test]
    fn a_window_not_yet_as_wide_as_the_client_is_left_alone() {
        assert_eq!(plan(&row(20, 39, 36), Some(120)), Vec::new());
    }

    #[test]
    fn the_agent_alone_beside_the_sidebar_gets_the_sidebar_only() {
        let panes = vec![
            pane("%1", "sidebar", 0, 20),
            pane("%2", "x · claude", 26, 70),
        ];
        assert_eq!(plan(&panes, None), vec![wide("%1", 25)]);
    }

    #[test]
    fn panels_get_the_rows_they_asked_for() {
        let mut top = pane("%4", "top", 26, 70);
        top.window_height = Some(40);
        top.height = Some(3);
        top.want_rows = Some(6);
        let mut turns = pane("%5", "x · turns", 26, 70);
        turns.want_rows = Some(20);
        turns.height = Some(5);
        let panes = vec![
            pane("%1", "sidebar", 0, 25),
            pane("%2", "x · claude", 26, 70),
            top,
            turns,
        ];

        assert_eq!(
            plan_heights(&panes, None),
            vec![tall("%4", 6), tall("%5", 12)]
        );
    }

    #[test]
    fn a_top_panel_never_takes_more_than_a_third() {
        let mut top = pane("%4", "top", 26, 70);
        top.window_height = Some(30);
        top.height = Some(3);
        top.want_rows = Some(25);
        let panes = vec![
            pane("%1", "sidebar", 0, 25),
            pane("%2", "x · claude", 26, 70),
            top,
        ];

        assert_eq!(plan_heights(&panes, None), vec![tall("%4", 10)]);
    }

    #[test]
    fn staleness_needs_the_shown_window_to_differ() {
        let mut pane = pane("%1", "sidebar", 0, 25);
        pane.active = Some(true);
        pane.window_width = 80;
        assert_eq!(
            (
                active_is_stale(&[pane.clone()], 100),
                active_is_stale(&[pane], 80)
            ),
            (true, false)
        );
    }
}
