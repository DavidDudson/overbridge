//! What a graph shows, as fractions of its plot: the renderer only scales and paints it.

use std::borrow::Cow;

use ob_gui_api::{Resource, Token};

/// A line the server acts on, drawn across the plot.
#[derive(Debug, Clone, PartialEq)]
pub struct Level {
    pub up: f32,
    pub label: String,
    pub label_top: f32,
}

/// A labelled height of the y axis.
#[derive(Debug, Clone, PartialEq)]
pub struct Tick {
    pub up: f32,
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bucket {
    /// Under the x axis; empty draws none.
    pub tick: String,
    /// Heads the hover readout.
    pub title: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Marks {
    Lines,
    /// One bar a bucket, each series a segment of it.
    Bars,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Point {
    /// Where a bar's segment starts; a line ignores it.
    pub from: f32,
    pub up: f32,
    /// The value as the hover readout shows it.
    pub text: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Series {
    pub name: String,
    pub token: Token,
    /// One a bucket; `None` is a gap.
    pub points: Vec<Option<Point>>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Graph {
    pub name: Cow<'static, str>,
    pub resource: Option<Resource>,
    pub latest: String,
    pub summary: String,
    pub levels: Vec<Level>,
    pub ticks: Vec<Tick>,
    pub buckets: Vec<Bucket>,
    pub marks: Marks,
    pub series: Vec<Series>,
}

/// A bucket's hover readout: each series that has a value there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reading<'a> {
    pub title: &'a str,
    pub rows: Vec<(Token, &'a str, &'a str)>,
}

#[expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    reason = "a screen position needs no more than f32"
)]
const fn float(count: usize) -> f32 {
    count as f32
}

impl Graph {
    #[must_use]
    pub const fn samples(&self) -> usize {
        self.buckets.len()
    }

    /// How far across the plot a bucket sits: a line's first and last on the edges, a bar's in the middle of its slot.
    #[must_use]
    pub fn across(&self, at: usize) -> f32 {
        match self.marks {
            Marks::Lines => float(at) / float(self.samples().saturating_sub(1).max(1)),
            Marks::Bars => (float(at) + 0.5) / float(self.samples().max(1)),
        }
    }

    /// The bucket nearest a place across the plot.
    #[must_use]
    pub fn nearest(&self, across: f32) -> Option<usize> {
        (0..self.samples()).min_by(|one, other| {
            (self.across(*one) - across)
                .abs()
                .total_cmp(&(self.across(*other) - across).abs())
        })
    }

    #[must_use]
    pub fn reading(&self, at: usize) -> Option<Reading<'_>> {
        let bucket = self.buckets.get(at)?;

        Some(Reading {
            title: &bucket.title,
            rows: self
                .series
                .iter()
                .filter_map(|series| {
                    let point = series.points.get(at)?.as_ref()?;

                    Some((series.token, series.name.as_str(), point.text.as_str()))
                })
                .collect(),
        })
    }

    /// A line's unbroken stretches as `(across, up)`: a gap ends one.
    #[must_use]
    pub fn runs(&self, series: &Series) -> Vec<Vec<(f32, f32)>> {
        series
            .points
            .split(Option::is_none)
            .scan(0_usize, |at, run| {
                let start = *at;
                *at = start.saturating_add(run.len()).saturating_add(1);

                Some((start, run))
            })
            .filter(|(_, run)| !run.is_empty())
            .map(|(start, run)| {
                run.iter()
                    .flatten()
                    .enumerate()
                    .map(|(offset, point)| (self.across(start.saturating_add(offset)), point.up))
                    .collect()
            })
            .collect()
    }

    /// The buckets to label when `room` labels fit: evenly spaced, the newest always among them.
    #[must_use]
    pub fn labelled(&self, room: usize) -> Vec<usize> {
        let step = self.samples().div_ceil(room.max(1)).max(1);
        let mut shown: Vec<usize> = (0..self.samples()).rev().step_by(step).collect();
        shown.reverse();

        shown
    }
}

/// `value` as a share of `top`.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "a share of the plot's height, 0..=1"
)]
#[must_use]
pub(crate) fn share(value: f64, top: f64) -> f32 {
    (value / top).clamp(0.0, 1.0) as f32
}

/// Zero, half and the top. A half its label cannot name apart is left out.
#[must_use]
pub(crate) fn ticks(top: f64, show: fn(f64) -> String) -> Vec<Tick> {
    let [low, half, high] = [0.0, 0.5, 1.0].map(|up: f64| Tick {
        up: share(up, 1.0),
        label: show(top * up),
    });
    let whole_only = [show(0.0), show(1.0)].contains(&show(0.5));
    // a small odd top has no whole number half way, so its label would name another height
    let inexact = whole_only && top < 20.0 && top.rem_euclid(2.0) != 0.0;
    let repeats = half.label == low.label || half.label == high.label;

    [
        Some(low),
        (!repeats && !inexact).then_some(half),
        Some(high),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// One line of `values`, gaps and all.
#[must_use]
pub(crate) fn line(
    name: &str,
    token: Token,
    values: impl IntoIterator<Item = Option<f64>>,
    top: f64,
    show: fn(f64) -> String,
) -> Series {
    Series {
        name: name.to_owned(),
        token,
        points: values
            .into_iter()
            .map(|value| {
                value.map(|value| Point {
                    from: 0.0,
                    up: share(value, top),
                    text: show(value),
                })
            })
            .collect(),
    }
}

/// Each group's segment of every bucket, stacked from the bottom in the order given; `None` is unmeasured.
#[must_use]
pub(crate) fn stacked(
    groups: Vec<(String, Token, Vec<Option<f64>>)>,
    buckets: usize,
    top: f64,
    show: fn(f64) -> String,
) -> Vec<Series> {
    let mut below = vec![0.0_f64; buckets];

    groups
        .into_iter()
        .map(|(name, token, values)| Series {
            name,
            token,
            points: below
                .iter_mut()
                .enumerate()
                .map(|(at, below)| {
                    let value = values.get(at).copied().flatten()?;
                    let from = *below;
                    *below += value;

                    Some(Point {
                        from: share(from, top),
                        up: share(*below, top),
                        text: show(value),
                    })
                })
                .collect(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    fn number(value: f64) -> String {
        format!("{value:.0}")
    }

    fn graph(marks: Marks, values: &[Option<f64>]) -> Graph {
        Graph {
            name: "Runs".into(),
            resource: None,
            latest: String::new(),
            summary: String::new(),
            levels: Vec::new(),
            ticks: Vec::new(),
            buckets: (0..values.len())
                .map(|at| Bucket {
                    tick: at.to_string(),
                    title: format!("day {at}"),
                })
                .collect(),
            marks,
            series: vec![line(
                "mean",
                Token::Series(0),
                values.iter().copied(),
                4.0,
                number,
            )],
        }
    }

    #[test]
    fn a_gap_ends_a_line() {
        let graph = graph(Marks::Lines, &[Some(1.0), Some(2.0), None, None, Some(4.0)]);

        assert_eq!(
            graph.runs(&graph.series[0]),
            [vec![(0.0, 0.25), (0.25, 0.5)], vec![(1.0, 1.0)]]
        );
    }

    #[rstest]
    #[case::line_start(Marks::Lines, 0.1, 0)]
    #[case::line_end(Marks::Lines, 0.9, 3)]
    #[case::bar_slot(Marks::Bars, 0.3, 1)]
    fn the_pointer_picks_the_nearest_bucket(
        #[case] marks: Marks,
        #[case] across: f32,
        #[case] bucket: usize,
    ) {
        let graph = graph(marks, &[Some(1.0); 4]);

        assert_eq!(graph.nearest(across), Some(bucket));
    }

    #[test]
    fn a_reading_leaves_out_a_series_with_no_value() {
        let graph = graph(Marks::Lines, &[Some(3.0), None]);

        assert_eq!(
            graph.reading(0).map(|read| (read.title, read.rows)),
            Some(("day 0", vec![(Token::Series(0), "mean", "3")]))
        );
        assert_eq!(graph.reading(1).map(|read| read.rows), Some(Vec::new()));
    }

    #[rstest]
    #[case::all_fit(8, &[0, 1, 2, 3, 4])]
    #[case::thinned_from_the_newest(2, &[1, 4])]
    fn x_labels_keep_the_newest_bucket(#[case] room: usize, #[case] shown: &[usize]) {
        assert_eq!(graph(Marks::Lines, &[None; 5]).labelled(room), shown);
    }

    #[rstest]
    #[case::three(4.0, &["0", "2", "4"])]
    #[case::half_repeats_the_top(1.0, &["0", "1"])]
    #[case::no_whole_half(3.0, &["0", "3"])]
    fn y_ticks_never_repeat_a_label(#[case] top: f64, #[case] labels: &[&str]) {
        let shown: Vec<String> = ticks(top, number)
            .into_iter()
            .map(|tick| tick.label)
            .collect();

        assert_eq!(shown, labels);
    }

    #[test]
    fn bars_stack_in_order_and_skip_the_unmeasured() {
        let series = stacked(
            vec![
                (
                    "test".to_owned(),
                    Token::Series(0),
                    vec![Some(1.0), Some(0.0), None],
                ),
                (
                    "lint".to_owned(),
                    Token::Series(1),
                    vec![Some(3.0), Some(2.0), None],
                ),
            ],
            3,
            4.0,
            number,
        );
        let spans: Vec<Vec<Option<(f32, f32)>>> = series
            .iter()
            .map(|series| {
                series
                    .points
                    .iter()
                    .map(|point| point.as_ref().map(|point| (point.from, point.up)))
                    .collect()
            })
            .collect();

        assert_eq!(
            spans,
            [
                vec![Some((0.0, 0.25)), Some((0.0, 0.0)), None],
                vec![Some((0.25, 1.0)), Some((0.0, 0.5)), None]
            ]
        );
    }
}
