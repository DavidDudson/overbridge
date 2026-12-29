use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    AnyElement, App, Bounds, Div, InteractiveElement as _, IntoElement as _, MouseButton,
    ParentElement as _, PathBuilder, Pixels, Point, ScrollEvent, Styled as _, Window, canvas, div,
    point, prelude::FluentBuilder as _, px, rgb,
};
use gpui_component::{Icon, Sizable as _};
use ob_gui_api::control_ids::{WORK_NODE, WORK_ZOOM_FIT, WORK_ZOOM_IN, WORK_ZOOM_OUT};
use ob_gui_api::metrics::graph::{
    BAR_H, BAR_W, DASH, FADED, PAD, RADIUS, STROKE, WHEEL_LINE, ZOOM_STEP,
};
use ob_gui_api::metrics::{TextStyle, size as sizes, space, text};
use ob_gui_api::{Theme, Token};
use ob_gui_views::{
    EdgeKind, GraphEdge, GraphFrame, GraphNode, GraphView, WorkGraph, wheel_factor,
};

use crate::click_log::Press as _;
use crate::controls::button::{Button, Variant};
use crate::controls::clickable::Clickable as _;
use crate::controls::view_header::{Control, OnPress, button_width, press_entry};
use crate::lucide::Lucide;

#[derive(Debug, Clone, Copy)]
pub(crate) enum GraphInput {
    Measured((f32, f32)),
    Press((f32, f32)),
    Drag((f32, f32)),
    Release,
    Pan((f32, f32)),
    Zoom(f32, (f32, f32)),
    Fit,
    Pick(usize),
}

pub(crate) type OnInput = Rc<dyn Fn(GraphInput, &mut Window, &mut App)>;

fn xy(at: Point<Pixels>) -> (f32, f32) {
    (f32::from(at.x), f32::from(at.y))
}

fn scaled(element: Div, style: TextStyle, zoom: f32) -> Div {
    element
        .text_size(px(f32::from(style.size) * zoom))
        .line_height(px(f32::from(style.line_height) * zoom))
}

const fn edge_token(edge: GraphEdge) -> Token {
    if edge.on_chain {
        return Token::Focus;
    }
    match edge.kind {
        EdgeKind::Finished => Token::StatusDone,
        EdgeKind::Waits | EdgeKind::Guess => Token::InkMuted,
    }
}

fn stroke(kind: EdgeKind) -> PathBuilder {
    let path = PathBuilder::stroke(px(STROKE));
    match kind {
        EdgeKind::Guess => path.dash_array(&[px(DASH), px(DASH)]),
        EdgeKind::Waits | EdgeKind::Finished => path,
    }
}

fn paint_edge(
    (edge, colour): (GraphEdge, u32),
    graph: &WorkGraph,
    view: &GraphView,
    origin: (f32, f32),
    window: &mut Window,
) {
    let (Some(from), Some(to)) = (graph.nodes.get(edge.from), graph.nodes.get(edge.to)) else {
        return;
    };
    let (zoom, pan) = (view.zoom(), view.pan());
    let place = |across: f32, down: f32| {
        point(
            px(across.mul_add(zoom, pan.0 + origin.0)),
            px(down.mul_add(zoom, pan.1 + origin.1)),
        )
    };
    let start = (from.left + graph.node.0, from.top + graph.node.1 / 2.0);
    let end = (to.left, to.top + graph.node.1 / 2.0);
    let bend = ((end.0 - start.0) / 2.0).abs().max(PAD * 4.0);
    let mut path = stroke(edge.kind);
    path.move_to(place(start.0, start.1));
    path.cubic_bezier_to(
        place(end.0, end.1),
        place(start.0 + bend, start.1),
        place(end.0 - bend, end.1),
    );
    if let Ok(path) = path.build() {
        window.paint_path(path, rgb(colour));
    }
}

fn edges(
    graph: Rc<WorkGraph>,
    view: GraphView,
    theme: &Theme,
    origin: Rc<Cell<(f32, f32)>>,
    input: OnInput,
) -> AnyElement {
    let colours: Vec<u32> = graph
        .edges
        .iter()
        .map(|edge| theme.color(edge_token(*edge)).hex())
        .collect();

    canvas(
        move |bounds: Bounds<Pixels>, window, cx| {
            origin.set(xy(bounds.origin));
            let size = (f32::from(bounds.size.width), f32::from(bounds.size.height));
            window.defer(cx, move |window, cx| {
                input(GraphInput::Measured(size), window, cx);
            });
        },
        move |bounds, (), window, _| {
            for (edge, colour) in graph.edges.iter().zip(&colours) {
                paint_edge((*edge, *colour), &graph, &view, xy(bounds.origin), window);
            }
        },
    )
    .absolute()
    .size_full()
    .into_any_element()
}

fn fact(label: &'static str, value: &str, token: Token, theme: &Theme, zoom: f32) -> Div {
    let paint = |token: Token| rgb(theme.color(token).hex());

    scaled(div(), text::CAPTION, zoom)
        .flex()
        .justify_between()
        .gap(px(PAD * zoom))
        .child(div().text_color(paint(Token::InkMuted)).child(label))
        .child(
            div()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .text_color(paint(token))
                .child(value.to_owned()),
        )
}

fn card(node: &GraphNode, size: (f32, f32), theme: &Theme, view: &GraphView) -> Div {
    let paint = |token: Token| rgb(theme.color(token).hex());
    let (zoom, pan) = (view.zoom(), view.pan());
    let border = if node.selected {
        Token::Focus
    } else if node.focus {
        Token::FocusItem
    } else {
        Token::Line
    };
    let background = if node.selected {
        Token::Selected
    } else {
        Token::Deck
    };
    let head = scaled(div(), text::CAPTION, zoom)
        .flex()
        .justify_between()
        .child(
            div()
                .text_color(paint(node.state.token))
                .child(node.state.text.clone()),
        )
        .child(
            div()
                .flex()
                .gap(px(PAD * zoom))
                .children(node.focus.then(|| {
                    div()
                        .flex()
                        .items_center()
                        .gap(px(f32::from(space::S4) * zoom))
                        .text_color(paint(Token::FocusItem))
                        .child(
                            Icon::new(Lucide::Target)
                                .with_size(px(f32::from(sizes::PRIORITY_ICON) * zoom))
                                .text_color(paint(Token::FocusItem)),
                        )
                        .child("focus")
                }))
                .children(node.priority.as_ref().map(|priority| {
                    div()
                        .text_color(paint(priority.token))
                        .child(priority.text.clone())
                }))
                .child(
                    div()
                        .text_color(paint(if node.focus {
                            Token::FocusItem
                        } else {
                            Token::InkMuted
                        }))
                        .child(node.id.clone()),
                ),
        );
    let title = scaled(div(), text::LABEL_STRONG, zoom)
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis()
        .text_color(paint(Token::InkBright))
        .child(node.title.clone());
    let facts = node
        .facts
        .iter()
        .map(|(label, value)| fact(label, &value.text, value.token, theme, zoom));

    div()
        .absolute()
        .left(px(node.left.mul_add(zoom, pan.0)))
        .top(px(node.top.mul_add(zoom, pan.1)))
        .w(px(size.0 * zoom))
        .h(px(size.1 * zoom))
        .flex()
        .flex_col()
        .gap(px(f32::from(space::S2) * zoom))
        .p(px(PAD * zoom))
        .overflow_hidden()
        .map(|card| {
            if node.focus {
                card.border_2()
            } else {
                card.border_1()
            }
        })
        .rounded(px(RADIUS * zoom))
        .border_color(paint(border))
        .bg(paint(background))
        .opacity(if node.faded { FADED } else { 1.0 })
        .child(head)
        .child(title)
        .children((!node.bar.is_empty()).then(|| bar(&node.bar, theme, zoom)))
        .children(facts)
        .children(
            node.progress
                .as_ref()
                .map(|done| fact("Subtasks", done, Token::Ink, theme, zoom)),
        )
}

fn bar(tasks: &[Token], theme: &Theme, zoom: f32) -> Div {
    div()
        .flex()
        .gap(px(zoom))
        .h(px(BAR_H * zoom))
        .children(tasks.iter().map(|&token| {
            div()
                .flex_1()
                .max_w(px(BAR_W * zoom))
                .h_full()
                .bg(rgb(theme.color(token).hex()))
        }))
}

fn cards(graph: &WorkGraph, theme: &Theme, view: &GraphView, input: &OnInput) -> Vec<AnyElement> {
    let (zoom, pan, room) = (view.zoom(), view.pan(), view.viewport());
    let shown = |node: &GraphNode| {
        let (left, top) = (
            node.left.mul_add(zoom, pan.0),
            node.top.mul_add(zoom, pan.1),
        );

        room.0 <= 0.0
            || (left < room.0
                && top < room.1
                && graph.node.0.mul_add(zoom, left) > 0.0
                && graph.node.1.mul_add(zoom, top) > 0.0)
    };

    graph
        .nodes
        .iter()
        .enumerate()
        .filter(|(_, node)| shown(node))
        .map(|(index, node)| {
            let input = Rc::clone(input);
            card(node, graph.node, theme, view)
                .id(("work-node", index))
                .clickable_unless(node.selected, theme)
                .on_press(WORK_NODE, move |_, window, cx| {
                    input(GraphInput::Pick(index), window, cx);
                })
                .into_any_element()
        })
        .collect()
}

fn frame(frame: &GraphFrame, theme: &Theme, view: &GraphView) -> Div {
    let paint = |token: Token| rgb(theme.color(token).hex());
    let (zoom, pan) = (view.zoom(), view.pan());

    div()
        .absolute()
        .left(px(frame.left.mul_add(zoom, pan.0)))
        .top(px(frame.top.mul_add(zoom, pan.1)))
        .w(px(frame.width * zoom))
        .h(px(frame.height * zoom))
        .border_1()
        .border_color(paint(Token::Line))
        .child(
            scaled(div(), text::LABEL_STRONG, zoom)
                .px(px(PAD * zoom))
                .py(px(PAD / 2.0 * zoom))
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .text_color(paint(Token::InkBright))
                .child(frame.title.clone()),
        )
}

fn legend(theme: &Theme, kinds: &[EdgeKind]) -> Div {
    let paint = |token: Token| rgb(theme.color(token).hex());
    let keys = kinds.iter().map(|&kind| {
        let mark = match kind {
            EdgeKind::Waits | EdgeKind::Finished => "──",
            EdgeKind::Guess => "┄┄",
        };
        let token = edge_token(GraphEdge {
            from: 0,
            to: 0,
            kind,
            on_chain: false,
        });

        div()
            .flex()
            .gap(px(f32::from(space::S6)))
            .child(div().text_color(paint(token)).child(mark))
            .child(
                div()
                    .text_color(paint(Token::InkMuted))
                    .child(kind.legend()),
            )
    });

    scaled(div(), text::CAPTION, 1.0)
        .absolute()
        .left(px(PAD))
        .bottom(px(PAD))
        .flex()
        .gap(px(PAD * 2.0))
        .px(px(PAD))
        .bg(paint(Token::Deck))
        .children(keys)
}

pub(crate) fn controls(theme: &Theme, view: &GraphView, input: &OnInput) -> Control {
    let paint = |token: Token| rgb(theme.color(token).hex());
    let centre = (view.viewport().0 / 2.0, view.viewport().1 / 2.0);
    let sends = [
        (
            "Zoom out",
            GraphInput::Zoom(ZOOM_STEP.recip(), centre),
            WORK_ZOOM_OUT,
        ),
        ("Zoom in", GraphInput::Zoom(ZOOM_STEP, centre), WORK_ZOOM_IN),
        ("Fit", GraphInput::Fit, WORK_ZOOM_FIT),
    ];
    let entries = sends
        .iter()
        .map(|&(label, send, control)| {
            let input = Rc::clone(input);
            let press: OnPress = Rc::new(move |window, cx| input(send, window, cx));
            press_entry(label, None, control, &press)
        })
        .collect();
    let [out, closer, fit] = sends.map(|(label, send, control)| {
        let input = Rc::clone(input);
        Button::new(label, label, theme)
            .variant(Variant::Secondary)
            .in_bar()
            .on_press(control, move |_, window, cx| input(send, window, cx))
    });
    let level = format!("{:.0}%", view.zoom() * 100.0);
    let gap = f32::from(space::S6);
    let width = sends
        .iter()
        .map(|(label, ..)| button_width(label) + gap)
        .sum::<f32>()
        + button_width(&level);
    let inline = div()
        .flex()
        .items_center()
        .gap(px(gap))
        .child(out)
        .child(div().text_color(paint(Token::InkMuted)).child(level))
        .child(closer)
        .child(fit)
        .into_any_element();

    Control {
        width,
        inline,
        entries,
    }
}

pub(crate) fn work_graph(
    graph: WorkGraph,
    view: GraphView,
    theme: &Theme,
    input: &OnInput,
    kinds: &[EdgeKind],
) -> AnyElement {
    let graph = Rc::new(graph);
    let origin = Rc::new(Cell::new((0.0_f32, 0.0_f32)));
    let frames: Vec<Div> = graph
        .frames
        .iter()
        .map(|found| frame(found, theme, &view))
        .collect();
    let nodes = cards(&graph, theme, &view, input);
    let lines = edges(
        Rc::clone(&graph),
        view,
        theme,
        Rc::clone(&origin),
        Rc::clone(input),
    );
    let [press, moved, released, outside, wheel] = [(); 5].map(|()| Rc::clone(input));

    div()
        .id("work-graph")
        .relative()
        .size_full()
        .overflow_hidden()
        .on_mouse_down(MouseButton::Left, move |event, window, cx| {
            press(GraphInput::Press(xy(event.position)), window, cx);
        })
        .on_mouse_move(move |event, window, cx| {
            if event.dragging() {
                moved(GraphInput::Drag(xy(event.position)), window, cx);
            }
        })
        .on_mouse_up(MouseButton::Left, move |_, window, cx| {
            released(GraphInput::Release, window, cx);
        })
        .on_mouse_up_out(MouseButton::Left, move |_, window, cx| {
            outside(GraphInput::Release, window, cx);
        })
        .on_scroll(move |event: &ScrollEvent, window, cx| {
            let delta = xy(event.delta.pixel_delta(px(WHEEL_LINE)));
            let send = if event.modifiers.secondary(cx) {
                let at = xy(event.position);
                let (left, top) = origin.get();
                GraphInput::Zoom(wheel_factor(delta.1), (at.0 - left, at.1 - top))
            } else {
                GraphInput::Pan(delta)
            };
            wheel(send, window, cx);
        })
        .children(frames)
        .child(lines)
        .children(nodes)
        .child(legend(theme, kinds))
        .into_any_element()
}
