use std::fmt::Write as _;

use super::manifest::{Contract, Metric, Plan};
use crate::pr_receipts::html::escaped;
use crate::pr_receipts::manifest::{Better, median};

const STYLE: &str = "body{font:16px/1.5 system-ui,sans-serif;max-width:52rem;margin:0 auto;padding:1.5rem;\
color:#1c1c1c;background:#fff}@media(prefers-color-scheme:dark){body{color:#e6e6e6;background:#171717}}\
h1{margin:0 0 .25rem}h2{margin:2rem 0 .5rem;font-size:1.1rem}pre{overflow:auto;padding:.75rem;\
border:1px solid #8884;border-radius:6px}img{max-width:100%;background:#fff;border-radius:6px}\
table{border-collapse:collapse;display:block;overflow:auto}td,th{border:1px solid #8884;padding:.3rem .6rem;\
text-align:left;vertical-align:top}.goal{font-size:1.2rem}summary{cursor:pointer;margin-top:2rem}";

#[derive(Debug, Default)]
pub(super) struct Media {
    pub diagram: Option<String>,
    pub designs: Vec<Option<String>>,
}

fn section(heading: &str, body: &str) -> String {
    if body.is_empty() {
        return String::new();
    }

    format!("<h2>{heading}</h2>\n{body}\n")
}

fn list(tag: &str, items: &[String]) -> String {
    if items.is_empty() {
        return String::new();
    }
    let rows = items.iter().fold(String::new(), |mut rows, item| {
        let _infallible = write!(rows, "<li>{}</li>", escaped(item));
        rows
    });

    format!("<{tag}>{rows}</{tag}>")
}

fn decisions(plan: &Plan) -> String {
    if plan.decisions.is_empty() {
        return String::new();
    }
    let rows = plan
        .decisions
        .iter()
        .fold(String::new(), |mut rows, decision| {
            let _infallible = write!(
                rows,
                "<tr><td>{}</td><td>{}</td><td>{}</td></tr>",
                escaped(&decision.question),
                escaped(&decision.choice),
                escaped(&decision.rejected)
            );
            rows
        });

    format!("<table><tr><th>Question</th><th>Choice</th><th>Rejected</th></tr>{rows}</table>")
}

fn designs(plan: &Plan, media: &Media) -> String {
    plan.designs
        .iter()
        .zip(&media.designs)
        .fold(String::new(), |mut shown_all, (design, image)| {
            let title = escaped(&design.title);
            let heading = design.url.as_ref().map_or_else(
                || title.clone(),
                |url| format!(r#"<a href="{}">{title}</a>"#, escaped(url)),
            );
            let shown = image.as_ref().map_or_else(String::new, |uri| {
                format!(r#"<img src="{uri}" alt="{title}">"#)
            });

            let _infallible = write!(shown_all, "<p>{heading}</p>{shown}");
            shown_all
        })
}

fn example(label: &str, text: Option<&String>) -> String {
    text.map_or_else(String::new, |text| {
        format!("<p>{label}</p><pre>{}</pre>", escaped(text))
    })
}

fn contract(contract: &Contract) -> String {
    format!(
        "<h3>{}</h3>{}{}{}",
        escaped(&contract.title),
        example("Request", contract.request.as_ref()),
        example("Response", contract.response.as_ref()),
        example("Schema", contract.schema.as_ref())
    )
}

fn metrics(metrics: &[Metric]) -> String {
    if metrics.is_empty() {
        return String::new();
    }
    let rows = metrics.iter().fold(String::new(), |mut rows, metric| {
        let better = match metric.better {
            Better::Lower => "lower",
            Better::Higher => "higher",
        };
        let _infallible = write!(
            rows,
            "<tr><td>{}</td><td>{} {unit}</td><td>{} {unit}</td><td>{better}</td><td>{}</td></tr>",
            escaped(&metric.name),
            median(&metric.baseline).unwrap_or_default(),
            metric.target,
            escaped(&metric.setup),
            unit = escaped(&metric.unit)
        );
        rows
    });

    format!(
        "<table><tr><th>Metric</th><th>Baseline (median)</th><th>Target</th><th>Better</th><th>Setup</th></tr>{rows}</table>"
    )
}

pub(super) fn page(plan: &Plan, media: &Media) -> String {
    let title = escaped(&plan.title);
    let diagram = media.diagram.as_ref().map_or_else(String::new, |uri| {
        format!(r#"<p><img src="{uri}" alt="Architecture diagram"></p>"#)
    });
    let contracts: String = plan.contracts.iter().map(contract).collect();
    let detail = [
        section("Steps", &list("ol", &plan.steps)),
        section("Assumptions", &list("ul", &plan.assumptions)),
        section("Out of scope", &list("ul", &plan.not_doing)),
    ]
    .concat();
    let body = [
        section(
            "Architecture",
            &format!("<p>{}</p>{diagram}", escaped(&plan.architecture)),
        ),
        section("Pattern", &format!("<p>{}</p>", escaped(&plan.pattern))),
        section("Decisions", &decisions(plan)),
        section("Design", &designs(plan, media)),
        section("Contracts", &contracts),
        section("Performance baseline", &metrics(&plan.metrics)),
    ]
    .concat();

    format!(
        r#"<!DOCTYPE html>
<html lang="en">
<meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>{title}</title>
<meta name="claude:search" content="An implementation plan on one page: goal, architecture, pattern and decisions, with any designs, example contracts and benchmarks.">
<style>{STYLE}</style>
<h1>{title}</h1>
<p class="goal">{goal}</p>
{body}<details><summary>Steps, assumptions, out of scope</summary>
{detail}</details>
</html>
"#,
        goal = escaped(&plan.goal)
    )
}
