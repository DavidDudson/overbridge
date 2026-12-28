use std::rc::Rc;

use gpui::{
    AnyElement, App, Bounds, InteractiveElement as _, IntoElement as _, ParentElement as _,
    PathBuilder, Pixels, Point, Rgba, StatefulInteractiveElement as _, Styled as _, Window, canvas,
    div, fill, point, px, relative, rgb, size as size_of,
};
use ob_gui_api::{
    Theme, Token,
    metrics::{perf_graph, size, space, text},
};
use ob_gui_views::{Bar, Graph, LegendEntry, Level, MachinePanel, ReachPanel, TrendRow};

use crate::fonts::Typeset as _;
use crate::resource_icon::resource_label;

const PER_ROW: usize = 2;

fn placed(bounds: Bounds<Pixels>) -> impl Fn((f32, f32)) -> Point<Pixels> {
    let left = f32::from(bounds.origin.x);
    let width = f32::from(bounds.size.width) - perf_graph::STROKE;
    let bottom =
        f32::from(bounds.origin.y) + f32::from(bounds.size.height) - perf_graph::STROKE / 2.0;
    let height = f32::from(bounds.size.height) - perf_graph::STROKE;

    move |(across, up)| {
        point(
            px(across.mul_add(width, left)),
            px((-up).mul_add(height, bottom)),
        )
    }
}

pub(crate) fn trace(bounds: Bounds<Pixels>, run: &[(f32, f32)], colour: Rgba, window: &mut Window) {
    let at = placed(bounds);
    let Some((first, rest)) = run.split_first() else {
        return;
    };
    let start = at(*first);
    let thickness = if rest.is_empty() {
        perf_graph::DOT
    } else {
        perf_graph::STROKE
    };
    let mut path = PathBuilder::stroke(px(thickness));
    path.move_to(start);
    if rest.is_empty() {
        path.line_to(point(px(f32::from(start.x) + perf_graph::DOT), start.y));
    }
    for next in rest {
        path.line_to(at(*next));
    }
    if let Ok(path) = path.build() {
        window.paint_path(path, colour);
    }
}

fn rule(
    bounds: Bounds<Pixels>,
    [from, to]: [(f32, f32); 2],
    colour: Rgba,
    dashed: bool,
    window: &mut Window,
) {
    let at = placed(bounds);
    let mut path = PathBuilder::stroke(px(1.0));
    if dashed {
        path = path.dash_array(&[px(perf_graph::DASH), px(perf_graph::DASH)]);
    }
    path.move_to(at(from));
    path.line_to(at(to));
    if let Ok(path) = path.build() {
        window.paint_path(path, colour);
    }
}

fn count_of(count: usize) -> f32 {
    f32::from(u16::try_from(count.max(1)).unwrap_or(u16::MAX))
}

/// Bars fill equal slots; a line's first and last samples sit on the edges, so theirs are halves.
fn columns(
    at: usize,
    samples: usize,
    bars: bool,
    on_hover: &OnHover,
) -> impl Iterator<Item = AnyElement> {
    let on_hover = Rc::clone(on_hover);
    let last = samples.saturating_sub(1);
    let step = count_of(if bars { samples } else { last }).recip();

    (0..samples).map(move |sample| {
        let on_hover = Rc::clone(&on_hover);
        div()
            .id((
                "perf-sample",
                at.saturating_mul(samples).saturating_add(sample),
            ))
            .flex_none()
            .w(relative(if !bars && (sample == 0 || sample == last) {
                step / 2.0
            } else {
                step
            }))
            .h_full()
            .on_hover(move |entered, window, cx| on_hover(at, sample, *entered, window, cx))
            .into_any_element()
    })
}

/// One segment, with a gap to the next bar and, when it is tall enough, to the segment below.
fn bar(bounds: Bounds<Pixels>, found: &Bar, samples: usize, colour: Rgba, window: &mut Window) {
    let slot = f32::from(bounds.size.width) / count_of(samples);
    let height = f32::from(bounds.size.height);
    let left = f32::from(u16::try_from(found.at).unwrap_or(u16::MAX))
        .mul_add(slot, f32::from(bounds.origin.x));
    let bottom = f32::from(bounds.origin.y) + height;
    let top = found.to.mul_add(-height, bottom);
    let tall = (found.to - found.from) * height;
    let tall = if tall > 2.0 { tall - 1.0 } else { tall };

    window.paint_quad(fill(
        Bounds::new(
            point(px(left), px(top)),
            size_of(px((slot - 1.0).max(1.0)), px(tall)),
        ),
        colour,
    ));
}

fn level(found: &Level, theme: &Theme) -> AnyElement {
    div()
        .absolute()
        .right_0()
        .top(px(found.label_top))
        .typeset(text::CAPTION)
        .text_color(rgb(theme.color(Token::InkMuted).hex()))
        .child(found.label.clone())
        .into_any_element()
}

pub(crate) fn graph(
    at: usize,
    found: &Graph,
    height: u16,
    theme: &Theme,
    on_hover: &OnHover,
) -> AnyElement {
    let paint = |token: Token| rgb(theme.color(token).hex());
    let ink = paint(Token::Ink);
    let muted = paint(Token::InkMuted);
    let line = paint(Token::Line);
    let runs = found.runs.clone();
    let median = found.median.clone();
    let levels: Vec<f32> = found.levels.iter().map(|level| level.up).collect();
    let cursor = found.cursor;
    let samples = found.samples;
    let bars: Vec<(Bar, Rgba)> = found
        .bars
        .iter()
        .map(|bar| (*bar, paint(bar.token)))
        .collect();
    let split = found.split;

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
                .children(
                    found
                        .ago
                        .clone()
                        .map(|ago| div().text_color(muted).child(ago)),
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
                .child(format!("{}  ·  top {}", found.summary, found.top)),
        )
        .child(
            div()
                .relative()
                .h(px(f32::from(height)))
                .border_b_1()
                .border_l_1()
                .border_color(paint(Token::Line))
                .child(
                    canvas(
                        |_, _, _| {},
                        move |bounds, (), window, _| {
                            for up in &levels {
                                rule(bounds, [(0.0, *up), (1.0, *up)], muted, true, window);
                            }
                            for (found, colour) in &bars {
                                bar(bounds, found, samples, *colour, window);
                            }
                            if let Some(across) = cursor {
                                rule(bounds, [(across, 0.0), (across, 1.0)], line, false, window);
                            }
                            for run in &median {
                                trace(bounds, run, muted, window);
                            }
                            for run in &runs {
                                trace(bounds, run, ink, window);
                            }
                        },
                    )
                    .size_full(),
                )
                .children(found.levels.iter().map(|found| level(found, theme)))
                .child(div().absolute().inset_0().flex().children(columns(
                    at,
                    found.samples,
                    split,
                    on_hover,
                ))),
        )
        .into_any_element()
}

/// One group of stacked graphs: its swatch, name and hovered value.
pub(crate) fn legend_entry(entry: &LegendEntry, theme: &Theme) -> AnyElement {
    let paint = |token: Token| rgb(theme.color(token).hex());

    div()
        .flex()
        .items_center()
        .gap(px(f32::from(space::S4)))
        .child(div().size(px(f32::from(space::S8))).bg(paint(entry.token)))
        .child(entry.label.clone())
        .children(
            entry
                .value
                .clone()
                .map(|value| div().text_color(paint(Token::InkBright)).child(value)),
        )
        .into_any_element()
}

pub(crate) type OnHover = Rc<dyn Fn(usize, usize, bool, &mut Window, &mut App)>;

/// The stage toggles, then the graphs they leave shown, two to a row.
fn reach(
    (chips, panel): (Vec<AnyElement>, ReachPanel),
    theme: &Theme,
    on_hover: &OnHover,
) -> AnyElement {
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
                            graph(
                                start.saturating_add(column),
                                found,
                                size::PERF_GRAPH,
                                theme,
                                on_hover,
                            )
                        }),
                    )
                }),
        )
        .into_any_element()
}

pub(crate) fn trends(
    rows: &[TrendRow],
    reached: Option<(Vec<AnyElement>, ReachPanel)>,
    theme: &Theme,
    on_hover: &OnHover,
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
                            graph(
                                first.saturating_add(column),
                                found,
                                size::PERF_GRAPH,
                                theme,
                                on_hover,
                            )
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
        .children(reached.map(|reached| reach(reached, theme, on_hover)))
        .into_any_element()
}

pub(crate) fn machine(panel: &MachinePanel, theme: &Theme, on_hover: &OnHover) -> AnyElement {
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
                            graph(at, found, size::PERF_GRAPH, theme, on_hover)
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
