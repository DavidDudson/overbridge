use gpui::{
    AnyElement, Bounds, InteractiveElement as _, IntoElement as _, ParentElement as _, PathBuilder,
    Pixels, Point, Rgba, StatefulInteractiveElement as _, Styled as _, Window, canvas, div, point,
    px, rgb,
};
use ob_gui_api::{
    Theme, Token,
    metrics::{perf_graph, size, space, text},
};
use ob_gui_views::{Graph, MachinePanel};

use crate::fonts::Typeset as _;

const PER_ROW: usize = 2;

fn trace(bounds: Bounds<Pixels>, run: &[(f32, f32)], colour: Rgba, window: &mut Window) {
    let left = f32::from(bounds.origin.x);
    let width = f32::from(bounds.size.width) - perf_graph::STROKE;
    let bottom =
        f32::from(bounds.origin.y) + f32::from(bounds.size.height) - perf_graph::STROKE / 2.0;
    let height = f32::from(bounds.size.height) - perf_graph::STROKE;
    let at = |(across, up): (f32, f32)| -> Point<Pixels> {
        point(
            px(across.mul_add(width, left)),
            px((-up).mul_add(height, bottom)),
        )
    };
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

fn graph(found: &Graph, theme: &Theme) -> AnyElement {
    let paint = |token: Token| rgb(theme.color(token).hex());
    let ink = paint(Token::Ink);
    let runs = found.runs.clone();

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
                    div()
                        .flex_1()
                        .text_color(paint(Token::InkBright))
                        .child(found.name),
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
                .h(px(f32::from(size::PERF_GRAPH)))
                .border_b_1()
                .border_l_1()
                .border_color(paint(Token::Line))
                .child(
                    canvas(
                        |_, _, _| {},
                        move |bounds, (), window, _| {
                            for run in &runs {
                                trace(bounds, run, ink, window);
                            }
                        },
                    )
                    .size_full(),
                ),
        )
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
        .children(panel.graphs.chunks(PER_ROW).map(|row| {
            div()
                .flex()
                .flex_none()
                .gap(px(f32::from(space::S12)))
                .children(row.iter().map(|found| graph(found, theme)))
        }))
        .children(panel.figures.iter().map(|row| {
            div()
                .flex()
                .flex_none()
                .gap(px(f32::from(space::S8)))
                .child(
                    div()
                        .w(px(f32::from(size::PERF_NAV)))
                        .flex_none()
                        .text_color(paint(Token::InkMuted))
                        .child(row.label),
                )
                .child(div().text_color(paint(Token::Ink)).child(row.text.clone()))
        }))
        .into_any_element()
}
