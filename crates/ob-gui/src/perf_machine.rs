use gpui::{
    AnyElement, InteractiveElement as _, IntoElement as _, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, px, rgb,
};
use ob_gui_api::{
    Theme, Token,
    metrics::{size, space, text},
};
use ob_gui_views::{FLOW_AT, FlowPanel, Graph, LegendEntry, MachinePanel, ReachPanel, TrendRow};

use crate::chart::Chart;
use crate::fonts::Typeset as _;
use crate::resource_icon::resource_label;

const PER_ROW: usize = 2;

pub(crate) fn graph(at: usize, found: &Graph, height: u16, theme: &Theme) -> AnyElement {
    let paint = |token: Token| rgb(theme.color(token).hex());

    div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(f32::from(space::S2)))
        .child(
            div()
                .flex()
                .items_end()
                .gap(px(f32::from(space::S8)))
                .child(
                    resource_label(found.resource, found.name.clone(), theme)
                        .flex_1()
                        .text_color(paint(Token::InkBright)),
                )
                .child(
                    div()
                        .typeset(text::HEADING)
                        .text_color(paint(Token::InkBright))
                        .child(found.latest.clone()),
                ),
        )
        .child(
            div()
                .text_color(paint(Token::InkMuted))
                .child(found.summary.clone()),
        )
        .child(
            div()
                .h(px(f32::from(height)))
                .child(Chart::new(at, found.clone(), theme)),
        )
        .into_any_element()
}

/// One group of stacked graphs: its swatch and name.
pub(crate) fn legend_entry(entry: &LegendEntry, theme: &Theme) -> AnyElement {
    let paint = |token: Token| rgb(theme.color(token).hex());

    div()
        .flex()
        .items_center()
        .gap(px(f32::from(space::S4)))
        .child(div().size(px(f32::from(space::S8))).bg(paint(entry.token)))
        .child(entry.label.clone())
        .into_any_element()
}

/// The stage toggles, then the graphs they leave shown, two to a row.
fn reach((chips, panel): (Vec<AnyElement>, ReachPanel), theme: &Theme) -> AnyElement {
    let ink = rgb(theme.color(Token::InkBright).hex());

    div()
        .flex()
        .flex_col()
        .flex_none()
        .gap(px(f32::from(space::S8)))
        .child(
            div()
                .typeset(text::HEADING)
                .text_color(ink)
                .child("Time to reach each stage"),
        )
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap(px(f32::from(space::S4)))
                .children(chips),
        )
        .children(
            panel
                .graphs
                .chunks(PER_ROW)
                .enumerate()
                .map(|(row_at, row)| {
                    let start = panel.first.saturating_add(row_at.saturating_mul(PER_ROW));

                    div().flex().gap(px(f32::from(space::S12))).children(
                        row.iter().enumerate().map(|(column, found)| {
                            graph(start.saturating_add(column), found, size::PERF_GRAPH, theme)
                        }),
                    )
                }),
        )
        .into_any_element()
}

/// The graph above a table and its fills.
pub(crate) fn flow(panel: &FlowPanel, theme: &Theme) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .flex_none()
        .gap(px(f32::from(space::S8)))
        .p(px(f32::from(space::S12)))
        .child(
            div()
                .flex()
                .child(graph(FLOW_AT, &panel.graph, size::PERF_GRAPH, theme)),
        )
        .children((!panel.legend.is_empty()).then(|| {
            div()
                .flex()
                .flex_wrap()
                .gap(px(f32::from(space::S12)))
                .text_color(rgb(theme.color(Token::InkMuted).hex()))
                .children(panel.legend.iter().map(|entry| legend_entry(entry, theme)))
        }))
        .into_any_element()
}

pub(crate) fn trends(
    rows: &[TrendRow],
    reached: Option<(Vec<AnyElement>, ReachPanel)>,
    theme: &Theme,
) -> AnyElement {
    let paint = |token: Token| rgb(theme.color(token).hex());
    let starts = rows.iter().scan(0_usize, |next, row| {
        let start = *next;
        *next = next.saturating_add(row.graphs.len());
        Some(start)
    });

    div()
        .id("perf-trends")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .gap(px(f32::from(space::S12)))
        .p(px(f32::from(space::S12)))
        .children(rows.iter().zip(starts).map(|(row, start)| {
            div()
                .flex()
                .flex_col()
                .flex_none()
                .gap(px(f32::from(space::S8)))
                .children(row.repo.clone().map(|repo| {
                    div()
                        .typeset(text::HEADING)
                        .text_color(paint(Token::InkBright))
                        .child(repo)
                }))
                .children(row.graphs.chunks(2).enumerate().map(|(line, pair)| {
                    let first = start.saturating_add(line.saturating_mul(2));

                    div().flex().gap(px(f32::from(space::S12))).children(
                        pair.iter().enumerate().map(move |(column, found)| {
                            graph(first.saturating_add(column), found, size::PERF_GRAPH, theme)
                        }),
                    )
                }))
                .children((!row.legend.is_empty()).then(|| {
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(px(f32::from(space::S12)))
                        .text_color(paint(Token::InkMuted))
                        .children(row.legend.iter().map(|entry| legend_entry(entry, theme)))
                }))
        }))
        .children(reached.map(|reached| reach(reached, theme)))
        .into_any_element()
}

pub(crate) fn machine(panel: &MachinePanel, theme: &Theme) -> AnyElement {
    let paint = |token: Token| rgb(theme.color(token).hex());

    div()
        .id("perf-machine")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .gap(px(f32::from(space::S12)))
        .p(px(f32::from(space::S12)))
        .children(
            panel
                .graphs
                .chunks(PER_ROW)
                .enumerate()
                .map(|(row_at, row)| {
                    div()
                        .flex()
                        .flex_none()
                        .gap(px(f32::from(space::S12)))
                        .children(row.iter().enumerate().map(|(column, found)| {
                            let at = row_at.saturating_mul(PER_ROW).saturating_add(column);
                            graph(at, found, size::PERF_GRAPH, theme)
                        }))
                }),
        )
        .children(panel.figures.iter().map(|row| {
            div()
                .flex()
                .flex_none()
                .gap(px(f32::from(space::S8)))
                .child(
                    resource_label(row.resource, row.label, theme)
                        .w(px(f32::from(size::PERF_NAV)))
                        .flex_none()
                        .text_color(paint(Token::InkMuted)),
                )
                .child(div().text_color(paint(Token::Ink)).child(row.text.clone()))
        }))
        .into_any_element()
}
