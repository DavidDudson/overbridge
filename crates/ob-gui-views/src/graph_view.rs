use ob_gui_api::metrics::graph::{DRAG_SLOP, MARGIN, WHEEL_LINE, ZOOM_MAX, ZOOM_MIN, ZOOM_STEP};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GraphView {
    zoom: f32,
    pan: (f32, f32),
    viewport: (f32, f32),
    fit: bool,
    reveal: bool,
    drag: Option<Drag>,
    dragged: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Drag {
    from: (f32, f32),
    last: (f32, f32),
}

impl Default for GraphView {
    fn default() -> Self {
        Self {
            zoom: 1.0,
            pan: (0.0, 0.0),
            viewport: (0.0, 0.0),
            fit: true,
            reveal: false,
            drag: None,
            dragged: false,
        }
    }
}

impl GraphView {
    #[must_use]
    pub const fn zoom(&self) -> f32 {
        self.zoom
    }

    #[must_use]
    pub const fn pan(&self) -> (f32, f32) {
        self.pan
    }

    #[must_use]
    pub const fn viewport(&self) -> (f32, f32) {
        self.viewport
    }

    pub const fn press(&mut self, at: (f32, f32)) {
        self.drag = Some(Drag { from: at, last: at });
        self.dragged = false;
    }

    pub fn drag(&mut self, at: (f32, f32)) -> bool {
        let Some(mut drag) = self.drag else {
            return false;
        };
        let far = (at.0 - drag.from.0).hypot(at.1 - drag.from.1) > DRAG_SLOP;
        if !self.dragged && !far {
            return false;
        }
        self.dragged = true;
        self.move_by(at.0 - drag.last.0, at.1 - drag.last.1);
        drag.last = at;
        self.drag = Some(drag);

        true
    }

    pub const fn release(&mut self) {
        self.drag = None;
    }

    #[must_use]
    pub const fn dragged(&self) -> bool {
        self.dragged
    }

    pub fn move_by(&mut self, dx: f32, dy: f32) {
        self.pan = (self.pan.0 + dx, self.pan.1 + dy);
    }

    pub fn zoom_at(&mut self, factor: f32, anchor: (f32, f32)) {
        let zoom = (self.zoom * factor).clamp(ZOOM_MIN, ZOOM_MAX);
        let scale = zoom / self.zoom;
        self.pan = (
            (self.pan.0 - anchor.0).mul_add(scale, anchor.0),
            (self.pan.1 - anchor.1).mul_add(scale, anchor.1),
        );
        self.zoom = zoom;
    }

    pub fn zoom_by(&mut self, factor: f32) {
        let centre = (self.viewport.0 / 2.0, self.viewport.1 / 2.0);
        self.zoom_at(factor, centre);
    }

    pub const fn ask_fit(&mut self) {
        self.fit = true;
    }

    pub const fn ask_reveal(&mut self) {
        self.reveal = true;
    }

    pub fn settle(
        &mut self,
        viewport: (f32, f32),
        graph: (f32, f32),
        selected: Option<((f32, f32), (f32, f32))>,
    ) -> bool {
        let before = *self;
        self.viewport = viewport;
        if viewport.0 <= 0.0 || viewport.1 <= 0.0 || graph.0 <= 0.0 || graph.1 <= 0.0 {
            return false;
        }
        if std::mem::take(&mut self.fit) {
            self.zoom = (viewport.0 / graph.0)
                .min(viewport.1 / graph.1)
                .clamp(ZOOM_MIN, 1.0);
            self.pan = (graph.0.mul_add(-self.zoom, viewport.0).max(0.0) / 2.0, 0.0);
        }
        if std::mem::take(&mut self.reveal)
            && let Some((at, size)) = selected
        {
            self.pan = (
                self.shown(self.pan.0, at.0, size.0, viewport.0),
                self.shown(self.pan.1, at.1, size.1, viewport.1),
            );
        }

        *self != before
    }

    fn shown(&self, pan: f32, start: f32, size: f32, room: f32) -> f32 {
        let low = (start - MARGIN).mul_add(self.zoom, pan);
        let high = (start + size + MARGIN).mul_add(self.zoom, pan);
        if low < 0.0 {
            pan - low
        } else if high > room {
            pan - (high - room).min(low)
        } else {
            pan
        }
    }
}

#[must_use]
pub fn wheel_factor(delta: f32) -> f32 {
    ZOOM_STEP.powf(delta / WHEEL_LINE)
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    #[rstest]
    #[case::one_line_up(20.0, 1.2)]
    #[case::sideways_only(0.0, 1.0)]
    #[case::two_lines_down(-40.0, 0.694_444_4)]
    fn the_wheel_zooms_by_how_far_it_turned(#[case] delta: f32, #[case] factor: f32) {
        assert!((wheel_factor(delta) - factor).abs() < 0.001);
    }

    fn settled(viewport: (f32, f32), graph: (f32, f32)) -> GraphView {
        let mut view = GraphView::default();
        view.settle(viewport, graph, None);

        view
    }

    #[rstest]
    #[case::a_small_graph_stays_full_size_and_centred((1000.0, 500.0), (600.0, 400.0), 1.0, (200.0, 0.0))]
    #[case::a_wide_graph_shrinks_to_fit((1000.0, 500.0), (2000.0, 500.0), 0.5, (0.0, 0.0))]
    #[case::a_huge_graph_stops_at_the_floor((100.0, 100.0), (4000.0, 4000.0), 0.25, (0.0, 0.0))]
    fn fit_shows_the_whole_graph(
        #[case] viewport: (f32, f32),
        #[case] graph: (f32, f32),
        #[case] zoom: f32,
        #[case] pan: (f32, f32),
    ) {
        let view = settled(viewport, graph);

        assert_eq!((view.zoom(), view.pan()), (zoom, pan));
    }

    #[test]
    fn zoom_holds_the_anchor_and_stays_in_range() {
        let mut view = settled((1000.0, 500.0), (1000.0, 500.0));

        view.zoom_at(2.0, (100.0, 50.0));
        assert_eq!((view.zoom(), view.pan()), (2.0, (-100.0, -50.0)));

        view.zoom_at(10.0, (0.0, 0.0));
        assert_eq!((view.zoom(), view.pan()), (2.0, (-100.0, -50.0)));
    }

    #[test]
    fn a_drag_pans_only_past_the_slop() {
        let mut view = settled((1000.0, 500.0), (1000.0, 500.0));
        view.press((10.0, 10.0));

        assert!(!view.drag((11.0, 10.0)), "a wobble is still a click");
        assert!(view.drag((30.0, 15.0)), "a drag pans");
        assert_eq!((view.pan(), view.dragged()), ((20.0, 5.0), true));

        view.release();
        assert!(!view.drag((90.0, 90.0)), "nothing pans after release");
    }

    #[test]
    fn pan_survives_a_redraw_and_reveal_brings_the_ticket_back() {
        let graph = (2000.0, 500.0);
        let mut view = settled((1000.0, 500.0), graph);
        view.zoom_by(2.0);
        view.move_by(-900.0, 0.0);
        let moved = view.pan();

        view.settle((1000.0, 500.0), graph, Some(((28.0, 28.0), (244.0, 138.0))));
        assert_eq!(view.pan(), moved);

        view.ask_reveal();
        view.settle((1000.0, 500.0), graph, Some(((28.0, 28.0), (244.0, 138.0))));
        assert_eq!(view.pan(), (0.0, 0.0));
    }
}
