//! Every graph of the window: one gpui-component `Plot` painting an `ob_gui_views::Graph`, with its axes and hover readout.

#![expect(
    clippy::arithmetic_side_effects,
    reason = "pixel positions are floats, which cannot overflow"
)]

use gpui::{
    AnyElement, App, Bounds, ElementId, Hsla, IntoElement as _, PathBuilder, Pixels, Point,
    SharedString, TextAlign, Window, fill, point, px, rgb, size,
};
use gpui_component::plot::label::{PlotLabel, Text, measure_text_width};
use gpui_component::plot::tooltip::{CrossLine, Dot, Tooltip, TooltipState};
use gpui_component::plot::{IntoPlot, Plot};
use ob_gui_api::{
    Theme, Token,
    metrics::{perf_graph, space, text},
};
use ob_gui_views::{Graph, Marks, Point as PlotPoint};

#[derive(IntoPlot)]
pub(crate) struct Chart {
    id: ElementId,
    graph: Graph,
    theme: Theme,
    /// The y labels' width, measured before anything reads where the plot starts.
    gutter: f32,
}

/// The part of the element the marks fill, inside the axes' labels.
#[derive(Clone, Copy)]
struct Area {
    left: f32,
    top: f32,
    width: f32,
    height: f32,
}

impl Area {
    fn at(self, origin: Point<Pixels>, (across, up): (f32, f32)) -> Point<Pixels> {
        origin + self.local((across, up))
    }

    fn local(self, (across, up): (f32, f32)) -> Point<Pixels> {
        point(
            px(across.mul_add(self.width, self.left)),
            px((1.0 - up).mul_add(self.height, self.top)),
        )
    }
}

impl Chart {
    pub(crate) fn new(at: usize, graph: Graph, theme: &Theme) -> Self {
        Self {
            id: ("graph", at).into(),
            graph,
            theme: theme.clone(),
            gutter: 0.0,
        }
    }

    fn colour(&self, token: Token) -> Hsla {
        rgb(self.theme.color(token).hex()).into()
    }

    /// Half a caption above, for the top label; a caption below when the buckets are labelled.
    fn area(&self, bounds: Bounds<Pixels>) -> Area {
        let caption = f32::from(text::CAPTION.line_height);
        let top = caption / 2.0;
        let labelled = self.graph.buckets.iter().any(|one| !one.tick.is_empty());
        let below = if labelled { caption } else { 0.0 };

        Area {
            left: self.gutter,
            top,
            width: (f32::from(bounds.size.width) - self.gutter - perf_graph::DOT).max(1.0),
            height: (f32::from(bounds.size.height) - top - below - 1.0).max(1.0),
        }
    }

    /// A bar's width, with a gap to the next one.
    fn slot(&self, area: Area) -> f32 {
        let samples = u16::try_from(self.graph.samples().max(1)).unwrap_or(u16::MAX);

        area.width / f32::from(samples)
    }

    fn label(&self, text: impl Into<SharedString>, at: Point<Pixels>, align: TextAlign) -> Text {
        Text::new(text, at, self.colour(Token::InkMuted))
            .font_size(px(f32::from(text::CAPTION.size)))
            .align(align)
    }

    fn rule(
        &self,
        ends: [Point<Pixels>; 2],
        token: Token,
        dashed: bool,
        window: &mut Window,
    ) {
        let mut path = PathBuilder::stroke(px(1.0));
        if dashed {
            path = path.dash_array(&[px(perf_graph::DASH), px(perf_graph::DASH)]);
        }
        let [from, to] = ends;
        path.move_to(from);
        path.line_to(to);
        if let Ok(path) = path.build() {
            window.paint_path(path, self.colour(token));
        }
    }

    fn paint_axes(&self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
        let area = self.area(bounds);
        let origin = bounds.origin;
        let caption = f32::from(text::CAPTION.line_height);

        for tick in &self.graph.ticks {
            let across = [0.0, 1.0].map(|across| area.at(origin, (across, tick.up)));
            self.rule(across, Token::Line, false, window);
        }
        self.rule(
            [(0.0, 0.0), (0.0, 1.0)].map(|end| area.at(origin, end)),
            Token::Line,
            false,
            window,
        );

        let ys = self.graph.ticks.iter().map(|tick| {
            let at = point(
                px(area.left - f32::from(space::S4)),
                area.local((0.0, tick.up)).y - px(caption / 2.0),
            );

            self.label(tick.label.clone(), at, TextAlign::Right)
        });
        let size = px(f32::from(text::CAPTION.size));
        let widest = self
            .graph
            .buckets
            .iter()
            .map(|one| measure_text_width(&one.tick.clone().into(), size, window))
            .fold(0.0, f32::max);
        // an end label sits half its width inward, so its neighbour needs that much more room
        let each = widest.mul_add(1.5, f32::from(space::S8));
        // Rounds down to the labels that fit; a graph too narrow for one still gets one.
        let room = std::iter::successors(Some(1_usize), |fits| fits.checked_add(1))
            .take_while(|fits| {
                u16::try_from(*fits).is_ok_and(|fits| f32::from(fits) * each <= area.width)
            })
            .last()
            .unwrap_or(1);
        let under = area.top + area.height + 1.0;
        let xs = self.graph.labelled(room).into_iter().filter_map(|at| {
            let tick = &self.graph.buckets.get(at)?.tick;
            let across = self.graph.across(at);
            let align = match across {
                ..=0.05 => TextAlign::Left,
                0.95.. => TextAlign::Right,
                _ => TextAlign::Center,
            };
            let place = point(area.local((across, 0.0)).x, px(under));

            (!tick.is_empty()).then(|| self.label(tick.clone(), place, align))
        });

        PlotLabel::new(ys.chain(xs).collect()).paint(&bounds, window, cx);
    }

    fn paint_levels(&self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
        let area = self.area(bounds);
        let labels = self.graph.levels.iter().map(|level| {
            let ends = [0.0, 1.0].map(|across| area.at(bounds.origin, (across, level.up)));
            self.rule(ends, Token::InkMuted, true, window);
            let at = point(px(area.left + area.width), px(level.label_top));

            self.label(level.label.clone(), at, TextAlign::Right)
        });
        let labels: Vec<Text> = labels.collect();

        PlotLabel::new(labels).paint(&bounds, window, cx);
    }

    fn bar(&self, area: Area, at: usize, found: &PlotPoint) -> Bounds<Pixels> {
        let width = (self.slot(area) - 2.0).max(1.0);
        let top = area.local((self.graph.across(at), found.up));
        let tall = (found.up - found.from) * area.height;
        // a hairline of ground parts a segment from the one below
        let tall = if tall > 2.0 { tall - 1.0 } else { tall };

        Bounds::new(
            point(top.x - px(width / 2.0), top.y),
            size(px(width), px(tall)),
        )
    }

    fn paint_bars(&self, bounds: Bounds<Pixels>, window: &mut Window) {
        let area = self.area(bounds);
        let bars = self.graph.series.iter().flat_map(|series| {
            let colour = self.colour(series.token);

            series
                .points
                .iter()
                .enumerate()
                .filter_map(move |(at, found)| Some((at, found.as_ref()?, colour)))
        });

        for (at, found, colour) in bars {
            let mut quad = self.bar(area, at, found);
            quad.origin += bounds.origin;
            window.paint_quad(fill(quad, colour));
        }
    }

    /// One unbroken stretch of a line; a lone point is a square, since it has no line to show it.
    fn paint_run(&self, places: &[Point<Pixels>], token: Token, window: &mut Window) {
        let colour = self.colour(token);
        match places {
            [] => {}
            [only] => {
                let half = px(perf_graph::DOT / 2.0);
                let square = Bounds::new(
                    point(only.x - half, only.y - half),
                    size(px(perf_graph::DOT), px(perf_graph::DOT)),
                );
                window.paint_quad(fill(square, colour));
            }
            [start, rest @ ..] => {
                let mut path = PathBuilder::stroke(px(perf_graph::STROKE));
                path.move_to(*start);
                for next in rest {
                    path.line_to(*next);
                }
                if let Ok(path) = path.build() {
                    window.paint_path(path, colour);
                }
            }
        }
    }

    fn paint_lines(&self, bounds: Bounds<Pixels>, window: &mut Window) {
        let area = self.area(bounds);
        let runs = self.graph.series.iter().flat_map(|series| {
            self.graph
                .runs(series)
                .into_iter()
                .map(move |run| (series.token, run))
        });

        for (token, run) in runs {
            let places: Vec<Point<Pixels>> = run
                .into_iter()
                .map(|place| area.at(bounds.origin, place))
                .collect();
            self.paint_run(&places, token, window);
        }
    }
}

impl Plot for Chart {
    fn prepaint(
        &mut self,
        _bounds: Bounds<Pixels>,
        window: &mut Window,
        _cx: &mut App,
    ) -> Vec<AnyElement> {
        let size = px(f32::from(text::CAPTION.size));
        let widest = self
            .graph
            .ticks
            .iter()
            .map(|tick| measure_text_width(&tick.label.clone().into(), size, window))
            .fold(0.0, f32::max);
        self.gutter = widest + f32::from(space::S8);

        Vec::new()
    }

    fn paint(&mut self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
        self.paint_axes(bounds, window, cx);
        match self.graph.marks {
            Marks::Bars => self.paint_bars(bounds, window),
            Marks::Lines => self.paint_lines(bounds, window),
        }
        self.paint_levels(bounds, window, cx);
    }

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn accessibility_label(&self) -> Option<SharedString> {
        Some(format!("{}: {}", self.graph.name, self.graph.latest).into())
    }

    fn tooltip_state(
        &self,
        position: Point<Pixels>,
        bounds: Bounds<Pixels>,
        _cx: &App,
    ) -> Option<TooltipState> {
        let area = self.area(bounds);
        let across = (f32::from(position.x) - area.left) / area.width;
        let at = self.graph.nearest(across)?;
        let dots = match self.graph.marks {
            Marks::Bars => Vec::new(),
            Marks::Lines => self
                .graph
                .series
                .iter()
                .filter_map(|series| series.points.get(at)?.as_ref())
                .map(|found| area.local((self.graph.across(at), found.up)))
                .collect(),
        };

        Some(TooltipState::new(
            at,
            point(area.local((self.graph.across(at), 0.0)).x, position.y),
            dots,
        ))
    }

    fn tooltip(
        &self,
        state: &TooltipState,
        cursor: Point<Pixels>,
        bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Option<AnyElement> {
        let area = self.area(bounds);
        let reading = self.graph.reading(state.index)?;
        let line = CrossLine::new(state.cross_line).span(area.top, area.height);
        let line = match self.graph.marks {
            Marks::Bars => line.band(px(self.slot(area))),
            // the library draws its hairline on a zero-width box, which paints nothing
            Marks::Lines => line.band(px(perf_graph::STROKE * 2.0)),
        };
        let colours = self
            .graph
            .series
            .iter()
            .filter(|series| series.points.get(state.index).is_some_and(Option::is_some))
            .map(|series| self.colour(series.token));
        let dots = state.dots.iter().zip(colours).map(|(place, colour)| {
            Dot::new(*place)
                .stroke(self.colour(Token::Deck))
                .fill(colour)
        });
        // state changes draw at once: no glide and no fade
        let tooltip = Tooltip::new(cursor, bounds.size)
            .gap(px(f32::from(space::S8)))
            .glide(false)
            .progress(1.0)
            .cross_line(line)
            .dots(dots)
            .title(reading.title.to_owned());
        let tooltip = reading
            .rows
            .iter()
            .fold(tooltip, |tooltip, (token, name, value)| {
                tooltip.row(
                    self.colour(*token),
                    (*name).to_owned(),
                    (*value).to_owned(),
                )
            });

        Some(tooltip.into_any_element())
    }
}
