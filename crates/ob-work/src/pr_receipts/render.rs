//! The documents made from a manifest, and where the inline part goes in a PR body. Pure: files arrive resolved and read.

use super::manifest::{Better, Kind, Metric, median};

const MARKER: &str = "<!-- receipts -->";
const START: &str = "<!-- receipts:start -->";
const END: &str = "<!-- receipts:end -->";
/// Around the part of the artifact that the PR body repeats.
const INLINE_START: &str = "<!-- receipts-inline:start -->";
const INLINE_END: &str = "<!-- receipts-inline:end -->";

/// An image or video, by path.
#[derive(Debug)]
pub(super) struct Media {
    pub path: String,
    pub video: bool,
}

#[derive(Debug)]
pub(super) enum Evidence<'doc> {
    Media {
        before: Option<Media>,
        after: Media,
    },
    Perf {
        setup: &'doc str,
        metrics: &'doc [Metric],
        chart: Option<String>,
    },
    /// The contents of the files.
    Text {
        before: Option<String>,
        after: String,
    },
}

#[derive(Debug)]
pub(super) struct Section<'doc> {
    pub title: &'doc str,
    pub kind: Kind,
    pub evidence: Evidence<'doc>,
}

fn media(title: &str, before: Option<&Media>, after: &Media) -> String {
    let image = |when: &str, path: &str| format!("![{title}{when}]({path})");
    let Some(before) = before else {
        return image("", &after.path);
    };
    let (old, new) = (image(" before", &before.path), image(" after", &after.path));

    // GitHub does not play a video inside a table cell.
    if before.video || after.video {
        format!("Before:\n\n{old}\n\nAfter:\n\n{new}")
    } else {
        format!("| Before | After |\n| --- | --- |\n| {old} | {new} |")
    }
}

pub(super) fn number(value: f64) -> String {
    if value != 0.0 && value.abs() < 1.0 {
        // Three significant digits, so a small value never prints as 0.
        return format!("{value:.2e}")
            .parse::<f64>()
            .map_or_else(|_why| value.to_string(), |rounded| rounded.to_string());
    }
    let text = format!("{value:.2}");

    text.trim_end_matches('0').trim_end_matches('.').to_owned()
}

fn runs(values: &[f64]) -> String {
    values
        .iter()
        .map(|value| number(*value))
        .collect::<Vec<_>>()
        .join(" / ")
}

fn change(before: f64, after: f64, better: Better) -> String {
    if before == 0.0 {
        return "n/a".to_owned();
    }
    let percent = (after - before) / before.abs() * 100.0;
    let good = match better {
        Better::Lower => percent < 0.0,
        Better::Higher => percent > 0.0,
    };
    let verdict = if percent == 0.0 {
        "same"
    } else if good {
        "better"
    } else {
        "worse"
    };

    format!("{percent:+.1}% ({verdict})")
}

fn row(metric: &Metric) -> String {
    let before = median(&metric.before).unwrap_or_default();
    let after = median(&metric.after).unwrap_or_default();
    let target = metric.target.map_or_else(|| "None".to_owned(), number);

    format!(
        "| {} ({}) | {target} | {} | {} | {} | {} | {} |",
        metric.name,
        metric.unit,
        number(before),
        runs(&metric.before),
        number(after),
        runs(&metric.after),
        change(before, after, metric.better),
    )
}

const MIN_CHARTED: usize = 3;

fn ratios(metrics: &[Metric]) -> Option<String> {
    let better = metrics.first()?.better;
    if metrics.len() < MIN_CHARTED || metrics.iter().any(|metric| metric.better != better) {
        return None;
    }
    let mut bars = metrics
        .iter()
        .map(|metric| {
            let before = median(&metric.before).filter(|before| *before > 0.0)?;
            let percent = median(&metric.after)? / before * 100.0;

            Some((metric.name.replace('"', "'"), percent))
        })
        .collect::<Option<Vec<_>>>()?;
    bars.sort_by(|left, right| left.1.total_cmp(&right.1));

    let names = bars
        .iter()
        .map(|(name, _)| format!("\"{name}\""))
        .collect::<Vec<_>>()
        .join(", ");
    let values = bars
        .iter()
        .map(|(_, percent)| number(*percent))
        .collect::<Vec<_>>()
        .join(", ");
    let top = bars
        .iter()
        .map(|(_, percent)| *percent)
        .fold(100.0, f64::max)
        * 1.1;
    let direction = match better {
        Better::Lower => "lower",
        Better::Higher => "higher",
    };

    Some(format!(
        "```mermaid\nxychart-beta horizontal\n  title \"After as % of before ({direction} is better)\"\n  x-axis [{names}]\n  y-axis 0 --> {}\n  bar [{values}]\n```",
        number(top),
    ))
}

fn perf(setup: &str, metrics: &[Metric], chart: Option<&str>) -> String {
    let rows = metrics.iter().map(row).collect::<Vec<_>>().join("\n");
    let table = format!(
        "{setup}\n\n| Metric | Target | Before (median) | Before runs | After (median) | After runs | Change |\n| --- | --- | --- | --- | --- | --- | --- |\n{rows}"
    );
    let chart = chart.map_or_else(|| ratios(metrics), |own| Some(fenced(own, "mermaid")));

    chart.map_or_else(|| table.clone(), |chart| format!("{table}\n\n{chart}"))
}

/// A fence longer than any run of backticks in `text`.
fn fenced(text: &str, language: &str) -> String {
    let longest = text
        .split(|ch| ch != '`')
        .map(str::len)
        .max()
        .unwrap_or_default();
    let fence = "`".repeat(longest.saturating_add(1).max(3));

    format!("{fence}{language}\n{}\n{fence}", text.trim_end())
}

fn text(kind: Kind, before: Option<&str>, after: &str) -> String {
    let language = if kind == Kind::Diagram {
        "mermaid"
    } else {
        "text"
    };
    let after = fenced(after, language);

    before.map_or_else(
        || after.clone(),
        |before| {
            format!(
                "Before:\n\n{}\n\nAfter:\n\n{after}",
                fenced(before, language)
            )
        },
    )
}

fn section(item: &Section<'_>) -> String {
    let body = match &item.evidence {
        Evidence::Media { before, after } => media(item.title, before.as_ref(), after),
        Evidence::Perf {
            setup,
            metrics,
            chart,
        } => perf(setup, metrics, chart.as_deref()),
        Evidence::Text { before, after } => text(item.kind, before.as_deref(), after),
    };

    format!("**{}**\n\n{body}", item.title)
}

/// The `receipts` artifact: what the PR body repeats between markers, then the rest.
pub(super) fn markdown(sections: &[Section<'_>]) -> String {
    let part = |inline: bool| {
        sections
            .iter()
            .filter(|item| item.kind.inline() == inline)
            .map(section)
            .collect::<Vec<_>>()
            .join("\n\n")
    };

    format!(
        "{INLINE_START}\n{}\n{INLINE_END}\n\n{}",
        part(true),
        part(false)
    )
    .trim_end()
    .to_owned()
}

/// The inline part of the published artifact.
pub(super) fn inline_part(document: &str) -> Option<&str> {
    let (_, rest) = document.split_once(INLINE_START)?;
    let (inline, _) = rest.split_once(INLINE_END)?;

    Some(inline.trim())
}

/// `body` with the receipts in it: over an earlier run's block, else at the template's marker, else at the end.
pub(super) fn spliced(body: &str, inline: &str) -> String {
    let block = if inline.is_empty() {
        format!("{START}\n{END}")
    } else {
        format!("{START}\n{inline}\n{END}")
    };
    let earlier = body.split_once(START).and_then(|(head, rest)| {
        let (_, tail) = rest.split_once(END)?;

        Some(format!("{head}{block}{tail}"))
    });

    earlier.unwrap_or_else(|| {
        if body.contains(MARKER) {
            body.replacen(MARKER, &block, 1)
        } else if body.is_empty() {
            block
        } else {
            format!("{body}\n\n{block}")
        }
    })
}
