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

/// The published page that compares the stills in `titles` with their baselines.
#[derive(Debug)]
pub(super) struct Compared<'doc> {
    /// Absent when no still fits on a page.
    pub url: Option<String>,
    pub sections: Vec<usize>,
    /// Titles of changed stills too large for the page.
    pub omitted: Vec<&'doc str>,
}

fn media(title: &str, before: Option<&Media>, after: &Media) -> String {
    let image = |which: &str, path: &str| format!("![{title}{which}]({path})");
    let Some(before) = before else {
        return image("", &after.path);
    };
    let (old, new) = (image(" baseline", &before.path), image(" new", &after.path));

    // GitHub does not play a video inside a table cell.
    if before.video || after.video {
        format!("Baseline:\n\n{old}\n\nNew:\n\n{new}")
    } else {
        format!("| Baseline | New |\n| --- | --- |\n| {old} | {new} |")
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

/// The new picture alone, for the PR body, and the baseline, for the rest of the artifact: the page compares them.
fn new_and_baseline(item: &Section<'_>) -> Option<(String, String)> {
    let Evidence::Media {
        before: Some(before),
        after,
    } = &item.evidence
    else {
        return None;
    };
    let title = item.title;

    Some((
        format!("**{title}**\n\n{}", media(title, None, after)),
        format!(
            "**{title}: baseline**\n\n![{title} baseline]({})",
            before.path
        ),
    ))
}

/// The `receipts` artifact: what the PR body repeats between markers, then the rest. A still `compared` covers shows
/// only its new picture in the body.
pub(super) fn markdown(sections: &[Section<'_>], compared: Option<&Compared<'_>>) -> String {
    let (shown, baselines): (Vec<_>, Vec<_>) = sections
        .iter()
        .enumerate()
        .filter(|(_, item)| item.kind.inline())
        .map(|(at, item)| {
            compared
                .filter(|compared| compared.sections.contains(&at))
                .and_then(|_| new_and_baseline(item))
                .map_or_else(|| (section(item), None), |(new, old)| (new, Some(old)))
        })
        .unzip();
    let link = compared
        .and_then(|compared| compared.url.as_deref())
        .map(|url| format!("[Screenshot diff]({url}): compare with the baseline"));
    let omitted = compared
        .filter(|compared| !compared.omitted.is_empty())
        .map(|compared| {
            format!(
                "Too large for the screenshot diff: {}",
                compared.omitted.join(", ")
            )
        });
    let inline = link
        .into_iter()
        .chain(omitted)
        .chain(shown)
        .collect::<Vec<_>>();
    let rest = baselines.into_iter().flatten().chain(
        sections
            .iter()
            .filter(|item| !item.kind.inline())
            .map(section),
    );

    format!(
        "{INLINE_START}\n{}\n{INLINE_END}\n\n{}",
        inline.join("\n\n"),
        rest.collect::<Vec<_>>().join("\n\n")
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
